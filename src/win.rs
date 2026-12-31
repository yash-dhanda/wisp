//! Windows-only parts (WebView2). main.rs calls them by the same names as the macOS ones.

use crate::network::{Kind, Proxy};
use std::path::{Path, PathBuf};

/// Ad and tracker blocking, and lite mode. WebView2 has no rule lists, so every request of a page
/// is checked as it is made, and blocked ones get an empty 403 instead.
pub mod adblock {
    use crate::rules::{Kind, blocked_url, lite_blocks, site_of};
    use std::{
        cell::{Cell, RefCell},
        collections::{BTreeSet, HashMap},
        rc::Rc,
    };
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, NavigationStartingEventHandler, WebResourceRequestedEventHandler, take_pwstr};
    use windows_core::{HSTRING, Interface, PWSTR};
    use wry::WebViewExtWindows;

    /// What one webview's hook goes by.
    #[derive(Default)]
    struct Switch {
        lite: Cell<bool>,
        /// Sites that may show their ads in this profile.
        ads_on: RefCell<BTreeSet<String>>,
        /// Where the page itself is going: that is never an ad, whatever the lists say.
        going: RefCell<String>,
        /// Ads and trackers stopped on the page.
        stopped: Cell<u32>,
    }

    thread_local! {
        /// Each hooked webview's switches, by its COM pointer. An entry whose hook is gone
        /// (its webview closed) holds the only count left and is dropped on the next `apply`.
        static ALL: RefCell<HashMap<usize, Rc<Switch>>> = Default::default();
    }

    fn of<T>(view: &wry::WebView, read: impl FnOnce(&Switch) -> T) -> Option<T> {
        let key = view.webview().as_raw() as usize;
        ALL.with_borrow(|all| all.get(&key).map(|switch| read(switch)))
    }

    pub fn init(_: &std::path::Path) {}

    pub fn apply(view: &wry::WebView) {
        let switch = Rc::new(Switch::default());
        let webview = view.webview();
        ALL.with_borrow_mut(|all| {
            all.retain(|_, switch| Rc::strong_count(switch) > 1);
            all.insert(webview.as_raw() as usize, switch.clone());
        });
        // SAFETY: COM calls on the thread that made the webview, as wry makes them.
        if let Err(e) = unsafe { hook(&webview, view.environment(), switch) } {
            eprintln!("ad blocking is off for this page: {e}");
        }
    }

    /// Lite mode for this webview: images, media, fonts and other sites' scripts are blocked.
    pub fn set_lite(view: &wry::WebView, on: bool) {
        of(view, |s| s.lite.set(on));
    }

    /// The sites that may show their ads in this webview.
    pub fn set_ads_on(view: &wry::WebView, sites: BTreeSet<String>) {
        of(view, |s| s.ads_on.replace(sites));
    }

    /// How many requests for ads and trackers were stopped on the page, or None where `site` may show them.
    pub fn stopped(view: &wry::WebView, site: &str) -> Option<u32> {
        of(view, |s| (!s.ads_on.borrow().contains(site)).then(|| s.stopped.get())).unwrap_or(Some(0))
    }

    unsafe fn hook(webview: &ICoreWebView2, env: ICoreWebView2Environment, switch: Rc<Switch>) -> windows_core::Result<()> {
        let every = HSTRING::from("*");
        unsafe {
            // Newer runtimes also send iframe and worker requests through the hook when asked to.
            match webview.cast::<ICoreWebView2_22>() {
                Ok(newer) => newer.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    &every,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?,
                Err(_) => webview.AddWebResourceRequestedFilter(&every, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?,
            }
            let start = switch.clone();
            let starting = NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                let url = take_pwstr(uri);
                start.going.replace(url.split('#').next().unwrap_or_default().to_string()); // as the request says it
                start.stopped.set(0);
                Ok(())
            }));
            webview.add_NavigationStarting(&starting, &mut 0)?;
            let handler = WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
                let Some(args) = args else { return Ok(()) };
                let mut uri = PWSTR::null();
                args.Request()?.Uri(&mut uri)?;
                let url = take_pwstr(uri);
                if *switch.going.borrow() == url {
                    return Ok(());
                }
                let page = || {
                    let mut page = PWSTR::null();
                    sender.as_ref().and_then(|webview| webview.Source(&mut page).ok()).map(|()| take_pwstr(page)).unwrap_or_default()
                };
                let ads_on = || {
                    let sites = switch.ads_on.borrow();
                    !sites.is_empty() && site_of(&page()).is_some_and(|at| sites.contains(&at))
                };
                let mut block = blocked_url(&url, page) && !ads_on();
                if block {
                    switch.stopped.set(switch.stopped.get().saturating_add(1));
                } else if switch.lite.get() {
                    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                    args.ResourceContext(&mut context)?;
                    let kind = if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE
                        || context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA
                        || context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT
                    {
                        Kind::Heavy
                    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT {
                        Kind::Script
                    } else {
                        Kind::Other
                    };
                    block = lite_blocks(kind, &url, &page());
                }
                if block {
                    let reply = env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?;
                    args.SetResponse(&reply)?;
                }
                Ok(())
            }));
            let mut token = 0;
            webview.add_WebResourceRequested(&handler, &mut token)
        }
    }
}

/// The WebView2 folder all profiles without a proxy share, inside wisp's profiles folder. Its dot
/// keeps it out of the profile list.
pub const SHARED: &str = ".webview2";
/// Holds the WebView2 folder of the profiles with a proxy, `PROXIED/RELAY`: all on wisp's relay.
const PROXIED: &str = ".webview2-proxy";
const RELAY: &str = "relay";
/// File in a profile's folder holding where WebView2 keeps that profile's site data, one folder
/// per line: a profile has one in each WebView2 folder it has run in, and getting a proxy, or losing
/// it, moves it to the other (`App::share_move` brings its logins along).
pub const DATA_FILE: &str = "webview2_data";
/// Deleted profiles' site-data folders that WebView2 still held, one per line, for next start.
const PENDING: &str = ".webview2_forget";

/// Note where WebView2 keeps this profile's site data, so deleting the profile can remove it.
/// An error means this WebView2 runtime has no profiles (older than 101): wry then puts every
/// webview in the same default profile, which would mix logins, so the caller must not use it.
pub fn remember_data(view: &wry::WebView, dir: &std::path::Path) -> windows_core::Result<()> {
    use webview2_com::{Microsoft::Web::WebView2::Win32::ICoreWebView2_13, take_pwstr};
    use windows_core::{Interface, PWSTR};
    use wry::WebViewExtWindows;
    // SAFETY: COM calls on the thread that made the webview; the string is taken (and freed) once.
    let path = unsafe {
        view.webview().cast::<ICoreWebView2_13>().and_then(|w| w.Profile()).and_then(|profile| {
            let mut path = PWSTR::null();
            profile.ProfilePath(&mut path).map(|()| take_pwstr(path))
        })
    };
    // Added to the file, not written over it: the profile may have run in another WebView2 folder
    // before its proxy changed, and that site data must still go when the profile is deleted.
    let path = path?;
    let file = dir.join(DATA_FILE);
    let known = std::fs::read_to_string(&file).unwrap_or_default();
    if !known.lines().any(|line| line.trim() == path) {
        let all: Vec<&str> = known.lines().map(str::trim).filter(|line| !line.is_empty()).chain([path.as_str()]).collect();
        let _ = std::fs::write(file, all.join("\n"));
    }
    Ok(())
}

/// The second lock on WebRTC of a profile with a proxy (`winproxy::with_rule`), put into the browser's
/// settings before it opens the profile, which it is in `env`. A new profile has none yet, so they begin
/// with this. The switch stands without it, so a failure is only written down.
pub fn second_lock(env: &Path, dir: &Path, name: &str) {
    let known = std::fs::read_to_string(dir.join(DATA_FILE)).unwrap_or_default();
    let data = known.lines().map(|line| PathBuf::from(line.trim())).find(|data| data.starts_with(env));
    let data = data.unwrap_or_else(|| env.join("EBWebView").join(format!("WV2Profile_{name}")));
    let (file, part) = (data.join("Preferences"), data.join("Preferences.wisp"));
    let text = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        text => text.unwrap_or("unreadable".to_string()),
    };
    let Some(text) = crate::winproxy::with_rule(&text) else { return };
    // By a file of its own, so the browser's is never half written.
    if let Err(e) = std::fs::create_dir_all(&data).and_then(|()| std::fs::write(&part, text)).and_then(|()| std::fs::rename(&part, &file)) {
        eprintln!("wisp: the second WebRTC lock could not be set: {e}");
        let _ = std::fs::remove_file(&part);
    }
}

/// Give the browser in the folder `env` this DNS service (None: Windows looks names up), before it
/// starts. Whether it has it now. One left over from wisp's last run writes that file when it ends, so
/// if there is something to change it is waited for, `limit` at most.
pub fn set_dns(env: &Path, url: Option<&str>, limit: std::time::Duration) -> bool {
    use std::{os::windows::fs::OpenOptionsExt, time::Instant};
    const IN_USE: i32 = 32; // ERROR_SHARING_VIOLATION
    let data = env.join("EBWebView");
    let (file, part, lock) = (data.join("Local State"), data.join("Local State.wisp"), data.join("lockfile"));
    let read = || match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        text => text.ok(),
    };
    let has = |text: &str| crate::dns::current(text).as_deref() == url;
    if read().is_some_and(|text| has(&text)) {
        return true;
    }
    let end = Instant::now() + limit;
    while std::fs::OpenOptions::new().read(true).share_mode(0).open(&lock).is_err_and(|e| e.raw_os_error() == Some(IN_USE)) {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let Some(text) = read() else { return false };
    let Some(new) = crate::dns::with_dns(&text, url) else { return has(&text) };
    // By a file of its own, so the browser's is never half written: the key to all cookies is in it.
    let done = std::fs::create_dir_all(&data).and_then(|()| std::fs::write(&part, new)).and_then(|()| std::fs::rename(&part, &file));
    if let Err(e) = &done {
        eprintln!("wisp: the DNS setting could not be saved for the browser: {e}");
        let _ = std::fs::remove_file(&part);
    }
    done.is_ok()
}

/// The folder of the profiles with a proxy.
pub fn relay_env(root: &Path) -> PathBuf {
    root.join(PROXIED).join(RELAY)
}

/// Where a profile's WebView2 browser lives, and the arguments to start it with, which replace wry's
/// own. Without a proxy: the folder all such profiles share. With one, `relay` is what wisp's
/// relay gave for it, and the folder is the one of all profiles on the relay. WebView2 reads the
/// arguments once per folder and fails a webview that opens it with others (HRESULT 0x8007139F),
/// so a proxy cannot be set on the shared folder, and all on the relay get the same ones.
/// An error means the profile must not open at all, never without its proxy. `autoplay` is the
/// builder's, which wry adds to its own arguments only, so it is added here to ours.
pub fn environment(root: &Path, relay: Option<&Proxy>, autoplay: bool) -> Result<(PathBuf, String), String> {
    let mut args = match relay {
        Some(relay) => crate::winproxy::browser_args(relay).ok_or("wisp's relay for proxies has no address.")?,
        None => crate::winproxy::base_args(),
    };
    if autoplay {
        args.push_str(" --autoplay-policy=no-user-gesture-required");
    }
    if relay.is_none() {
        return Ok((root.join(SHARED), args));
    }
    let dir = relay_env(root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not make the browser folder for proxies: {e}"))?;
    Ok((dir, args))
}

/// Answer every request of this webview with an empty page, so it can stand on any site's address
/// and reach what that site stored without anything leaving this PC. The page may load nothing
/// either, not even an icon.
pub fn blank(view: &wry::WebView) -> windows_core::Result<()> {
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, WebResourceRequestedEventHandler};
    use windows_core::{HSTRING, Interface};
    use wry::WebViewExtWindows;
    let (webview, env) = (view.webview(), view.environment());
    let every = HSTRING::from("*");
    // SAFETY: COM calls on the thread that made the webview, as wry makes them.
    unsafe {
        match webview.cast::<ICoreWebView2_22>() {
            Ok(newer) => newer.AddWebResourceRequestedFilterWithRequestSourceKinds(
                &every,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?,
            Err(_) => webview.AddWebResourceRequestedFilter(&every, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?,
        }
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let headers = HSTRING::from("Content-Type: text/html\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'");
            args.SetResponse(&env.CreateWebResourceResponse(None, 200, &HSTRING::from("OK"), &headers)?)
        }));
        let mut token = 0;
        webview.add_WebResourceRequested(&handler, &mut token)
    }
}

/// Run this thread's message loop until `rx` has an answer: WebView2 gives its answers there. None
/// when there is none within `limit`, which a browser that has just died never gives.
fn wait<T>(rx: &std::sync::mpsc::Receiver<T>, limit: std::time::Duration) -> Option<T> {
    use std::{sync::mpsc::TryRecvError, time::Instant};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostQuitMessage, QS_ALLINPUT, TranslateMessage, WM_QUIT,
    };
    let end = Instant::now() + limit;
    loop {
        match rx.try_recv() {
            Ok(got) => return Some(got),
            Err(TryRecvError::Disconnected) => return None,
            Err(TryRecvError::Empty) => {}
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        // SAFETY: the usual message loop, on this thread's own queue, with a valid out-pointer.
        unsafe {
            MsgWaitForMultipleObjectsEx(None, left.as_millis() as u32 + 1, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = MSG::default();
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32); // for the app's own loop
                    return None;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Wait, `limit` at most, until the browser is done with the files of a profile whose last view closed:
/// its cookies and its site storage. `dir` is the profile's own folder, `env` the WebView2 folder.
pub fn settle(dir: &Path, env: &Path, limit: std::time::Duration) {
    use std::{os::windows::fs::OpenOptionsExt, time::Instant};
    const IN_USE: i32 = 32; // ERROR_SHARING_VIOLATION
    let known = std::fs::read_to_string(dir.join(DATA_FILE)).unwrap_or_default();
    let Some(data) = known.lines().map(|line| Path::new(line.trim())).find(|data| data.starts_with(env)) else { return };
    let end = Instant::now() + limit;
    let (_open, never) = std::sync::mpsc::channel::<()>();
    for file in [data.join("Network").join("Cookies"), data.join("Local Storage").join("leveldb").join("LOCK")] {
        // Opened for wisp alone, which fails while the browser has it open.
        let held = || std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).is_err_and(|e| e.raw_os_error() == Some(IN_USE));
        while held() && Instant::now() < end {
            wait(&never, std::time::Duration::from_millis(10));
        }
    }
}

/// Every cookie of this webview's profile, read within `limit`. Not through wry, whose cookie type
/// cannot tell a cookie of one host from one for its subdomains too.
pub fn cookies(view: &wry::WebView, limit: std::time::Duration) -> Result<Vec<crate::share::Cookie>, String> {
    use crate::share::Cookie;
    use webview2_com::{GetCookiesCompletedHandler, Microsoft::Web::WebView2::Win32::*, take_pwstr};
    use windows_core::{BOOL, Interface, PCWSTR, PWSTR};
    use wry::WebViewExtWindows;

    // SAFETY (all of it): COM calls on the thread that made the webview, with valid out-pointers;
    // each string is taken (and freed) once.
    unsafe fn text(read: impl FnOnce(*mut PWSTR) -> windows_core::Result<()>) -> windows_core::Result<String> {
        let mut out = PWSTR::null();
        read(&mut out)?;
        Ok(take_pwstr(out))
    }
    unsafe fn one(c: &ICoreWebView2Cookie) -> windows_core::Result<Cookie> {
        unsafe {
            let (mut secure, mut http_only, mut session, mut expires) = (BOOL::default(), BOOL::default(), BOOL::default(), 0.0);
            let mut site = COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX;
            c.IsSecure(&mut secure)?;
            c.IsHttpOnly(&mut http_only)?;
            c.IsSession(&mut session)?;
            c.Expires(&mut expires)?;
            c.SameSite(&mut site)?;
            let domain = text(|p| c.Domain(p))?.to_ascii_lowercase();
            Ok(Cookie {
                name: text(|p| c.Name(p))?,
                value: text(|p| c.Value(p))?,
                host_only: !domain.starts_with('.'),
                domain: domain.trim_start_matches('.').to_string(),
                path: text(|p| c.Path(p))?,
                expires: if session.as_bool() || expires <= 0.0 { 0 } else { expires as i64 },
                secure: secure.as_bool(),
                http_only: http_only.as_bool(),
                same_site: match site {
                    COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT => "strict",
                    COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE if secure.as_bool() => "none",
                    COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE => "",
                    _ => "lax",
                },
            })
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let ask = || unsafe {
        view.webview().cast::<ICoreWebView2_2>()?.CookieManager()?.GetCookies(
            PCWSTR::null(),
            &GetCookiesCompletedHandler::create(Box::new(move |error, list| {
                let read = || -> windows_core::Result<Vec<Cookie>> {
                    error?;
                    let Some(list) = list else { return Ok(Vec::new()) };
                    let mut count = 0;
                    list.Count(&mut count)?;
                    Ok((0..count).filter_map(|i| list.GetValueAtIndex(i).and_then(|c| one(&c)).ok()).filter(Cookie::valid).collect())
                };
                let _ = tx.send(read());
                Ok(())
            })),
        )
    };
    ask().map_err(|e| format!("Could not read the cookies: {e}"))?;
    wait(&rx, limit).ok_or("Could not read the cookies: the browser did not answer.")?.map_err(|e| format!("Could not read the cookies: {e}"))
}

/// Remove every cookie of this webview's profile.
pub fn drop_cookies(view: &wry::WebView) -> windows_core::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2;
    use windows_core::Interface;
    use wry::WebViewExtWindows;
    // SAFETY: COM calls on the thread that made the webview.
    unsafe { view.webview().cast::<ICoreWebView2_2>()?.CookieManager()?.DeleteAllCookies() }
}

/// Remove what every site has in local storage in this webview's profile, and wait until it is gone.
pub fn drop_saved(view: &wry::WebView, limit: std::time::Duration) -> Result<(), String> {
    use webview2_com::{ClearBrowsingDataCompletedHandler, Microsoft::Web::WebView2::Win32::*};
    use windows_core::Interface;
    use wry::WebViewExtWindows;
    let (tx, rx) = std::sync::mpsc::channel();
    // SAFETY: COM calls on the thread that made the webview.
    let ask = || unsafe {
        view.webview().cast::<ICoreWebView2_13>()?.Profile()?.cast::<ICoreWebView2Profile2>()?.ClearBrowsingData(
            COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE,
            &ClearBrowsingDataCompletedHandler::create(Box::new(move |done| {
                let _ = tx.send(done);
                Ok(())
            })),
        )
    };
    ask().map_err(|e| e.to_string())?;
    wait(&rx, limit).ok_or("the browser did not answer")?.map_err(|e| e.to_string())
}

/// Put one cookie into this webview's profile.
pub fn set_cookie(view: &wry::WebView, c: &crate::share::Cookie) -> windows_core::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use windows_core::{HSTRING, Interface};
    use wry::WebViewExtWindows;
    let domain = if c.host_only { c.domain.clone() } else { format!(".{}", c.domain) };
    // SAFETY: COM calls on the thread that made the webview, with strings that outlive them.
    unsafe {
        let manager = view.webview().cast::<ICoreWebView2_2>()?.CookieManager()?;
        let cookie = manager.CreateCookie(&HSTRING::from(&c.name), &HSTRING::from(&c.value), &HSTRING::from(domain), &HSTRING::from(&c.path))?;
        if c.expires > 0 {
            cookie.SetExpires(c.expires as f64)?;
        }
        cookie.SetIsHttpOnly(c.http_only)?;
        cookie.SetIsSecure(c.secure)?;
        match c.same_site {
            "lax" => cookie.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX)?,
            "strict" => cookie.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT)?,
            "none" => cookie.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE)?,
            _ => {}
        }
        manager.AddOrUpdateCookie(&cookie)
    }
}

/// Give wisp's relay the login that means this webview's profile. Nothing is done for a profile
/// without a proxy. A login request is answered only if it names the relay (for a proxy WebView2
/// gives the proxy's address, for a site the site's); any other is left alone, so WebView2 asks the
/// user. An error means this WebView2 runtime cannot raise the event (older than 1.0.1150.38).
pub fn proxy_login(view: &wry::WebView, proxy: &Proxy) -> windows_core::Result<()> {
    use crate::winproxy::{Throttle, uri_is_proxy};
    use std::{cell::RefCell, time::Instant};
    use webview2_com::{BasicAuthenticationRequestedEventHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2_10, take_pwstr};
    use windows_core::{HSTRING, Interface, PWSTR};
    use wry::WebViewExtWindows;
    if proxy.kind != Kind::Http || !proxy.is_on() || (proxy.user.is_empty() && proxy.pass.is_empty()) {
        return Ok(());
    }
    let (proxy, limit) = (proxy.clone(), RefCell::new(Throttle::default()));
    let handler = BasicAuthenticationRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: COM calls on the thread that made the webview, with valid out-pointers; the
        // string is taken (and freed) once. Not answering leaves the default login box.
        unsafe {
            let mut uri = PWSTR::null();
            args.Uri(&mut uri)?;
            if uri_is_proxy(&take_pwstr(uri), &proxy) && limit.borrow_mut().allow(Instant::now()) {
                let reply = args.Response()?;
                reply.SetUserName(&HSTRING::from(proxy.user.as_str()))?;
                reply.SetPassword(&HSTRING::from(proxy.pass.as_str()))?;
            }
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: COM call on the thread that made the webview, as wry makes them.
    unsafe { view.webview().cast::<ICoreWebView2_10>()?.add_BasicAuthenticationRequested(&handler, &mut token) }
}

/// Reading a file for wisp as a profile, over its connection and without touching its page: a site can
/// forbid its page everything, also to fetch the files a userscript needs, as GitHub's raw files do.
/// The browser's own loader (the DevTools one) is under no page's rules.
pub mod read {
    use crate::{json, network};
    use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2};
    use windows_core::HSTRING;
    use wry::WebViewExtWindows;

    /// Type and bytes, or why not.
    pub type Answer = Result<(String, Vec<u8>), String>;
    type Done = Box<dyn FnOnce(Answer)>;

    /// One question to the browser; `then` gets its answer on this thread.
    fn call(view: &ICoreWebView2, method: &str, ask: String, then: impl FnOnce(Result<json::Json, String>) + 'static) {
        let then = std::rc::Rc::new(std::cell::Cell::new(Some(then)));
        let answered = then.clone();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |error, answer| {
            if let Some(then) = answered.take() {
                then(error.map_err(|e| e.message()).and_then(|()| json::parse(&answer).ok_or("the browser's answer cannot be read".into())));
            }
            Ok(())
        }));
        // SAFETY: COM call on the thread that made the webview, with strings that outlive it.
        if let Err(e) = unsafe { view.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(ask), &handler) }
            && let Some(then) = then.take()
        {
            then(Err(e.message()));
        }
    }

    /// Ask for `url`, at most `limit` bytes of it. With `cookies` the profile's own go with the request.
    pub fn file(view: &wry::WebView, url: &str, cookies: bool, limit: usize, done: impl FnOnce(Answer) + 'static) {
        let (view, url, done) = (view.webview(), crate::userscripts::js_string(url), Box::new(done) as Done);
        call(&view.clone(), "Page.getFrameTree", "{}".into(), move |tree| {
            let frame = match tree {
                Ok(tree) => tree.get("frameTree").and_then(|t| t.get("frame")).and_then(|f| f.get("id")).and_then(|i| i.str()).map(String::from),
                Err(why) => return done(Err(why)),
            };
            let Some(frame) = frame else { return done(Err("the page is not there".into())) };
            let ask = format!(
                r#"{{"frameId":{},"url":{url},"options":{{"disableCache":true,"includeCredentials":{cookies}}}}}"#,
                crate::userscripts::js_string(&frame)
            );
            call(&view.clone(), "Network.loadNetworkResource", ask, move |answer| {
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(why) => return done(Err(why)),
                };
                let Some(got) = answer.get("resource") else { return done(Err("the browser gave nothing".into())) };
                let status = got.get("httpStatusCode").and_then(|s| s.num()).unwrap_or(0.0) as u32;
                let kind = match got.get("headers") {
                    Some(json::Json::Obj(all)) => all.iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type")).and_then(|(_, v)| v.str()),
                    _ => None,
                };
                let kind = kind.and_then(|k| k.split(';').next()).unwrap_or("application/octet-stream").trim().to_string();
                let stream = got.get("stream").and_then(|s| s.str()).map(String::from);
                let why = if status >= 300 {
                    Some(format!("the site answered {status}"))
                } else if got.get("success").and_then(|s| s.bool()) != Some(true) {
                    Some(got.get("netErrorName").and_then(|e| e.str()).unwrap_or("it could not be fetched").to_string())
                } else {
                    None
                };
                match (why, stream) {
                    (None, Some(stream)) => rest(view, stream, limit, Vec::new(), Box::new(move |bytes| done(bytes.map(|b| (kind, b))))),
                    (why, stream) => {
                        if let Some(stream) = stream {
                            close(&view, &stream);
                        }
                        done(Err(why.unwrap_or_else(|| "it came back empty".into())))
                    }
                }
            });
        });
    }

    fn close(view: &ICoreWebView2, stream: &str) {
        call(view, "IO.close", format!(r#"{{"handle":{}}}"#, crate::userscripts::js_string(stream)), |_| {});
    }

    /// The bytes of `stream`, one piece after another.
    fn rest(view: ICoreWebView2, stream: String, limit: usize, mut so_far: Vec<u8>, done: Box<dyn FnOnce(Result<Vec<u8>, String>)>) {
        let ask = format!(r#"{{"handle":{},"size":1048576}}"#, crate::userscripts::js_string(&stream));
        call(&view.clone(), "IO.read", ask, move |answer| {
            let piece = answer.and_then(|a| {
                let data = a.get("data").and_then(|d| d.str()).ok_or("a piece of it is missing")?;
                let bytes = match a.get("base64Encoded").and_then(|b| b.bool()) {
                    Some(true) => network::unbase64(data).ok_or("a piece of it cannot be read")?,
                    _ => data.as_bytes().to_vec(),
                };
                Ok((bytes, a.get("eof").and_then(|e| e.bool()) == Some(true)))
            });
            let fail = match piece {
                Ok((bytes, end)) => {
                    so_far.extend(bytes);
                    if so_far.len() > limit {
                        Some("it is too big".to_string())
                    } else if end {
                        None
                    } else {
                        return rest(view, stream, limit, so_far, done);
                    }
                }
                Err(why) => Some(why),
            };
            close(&view, &stream);
            done(fail.map_or(Ok(so_far), Err));
        });
    }
}

/// How many addresses `no_other_apps` has kept from another app, for `--apptest`.
pub static HELD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Keep a proxied profile's page from handing an address to another app (`mailto:`, `microsoft-edge:`,
/// an app's own scheme), which would connect its own way. WebView2 asks about it here for the page
/// and its frames, before its own "open this app?" box and also where the user once ticked "always
/// allow": cancelled, nothing is shown and nothing opens, as on macOS. New windows need nothing here,
/// wry refuses them all. An error means this WebView2 runtime cannot raise the event (older than
/// 1.0.1823.32), so the profile must not open.
pub fn no_other_apps(view: &wry::WebView) -> windows_core::Result<()> {
    use webview2_com::{LaunchingExternalUriSchemeEventHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2_18};
    use windows_core::Interface;
    use wry::WebViewExtWindows;
    let handler = LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: a setter of the event's own args, on the thread that made the webview.
        unsafe { args.SetCancel(true)? };
        HELD.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: COM call on the thread that made the webview, as wry makes them.
    unsafe { view.webview().cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(&handler, &mut token) }
}

/// Remove a deleted profile's site data now, and again at the next start: the shared browser
/// process may still hold the profile and write files back after a removal that looked done.
/// `data` is the profile's `DATA_FILE` as read, one folder per line. Only a profile folder inside
/// one of wisp's own WebView2 folders is ever removed (see `ours`).
pub fn forget(root: &Path, data: &Path) {
    for data in data.to_string_lossy().lines().map(str::trim).filter(|line| !line.is_empty()) {
        let data = Path::new(data);
        if ours(root, data) {
            let _ = std::fs::remove_dir_all(data);
            use std::io::Write;
            if let Ok(mut list) = std::fs::OpenOptions::new().create(true).append(true).open(root.join(PENDING)) {
                let _ = writeln!(list, "{}", data.display());
            }
        }
    }
}

/// Retry the removals `forget` could not finish. Run before any webview opens the folder.
pub fn forget_pending(root: &std::path::Path) {
    let file = root.join(PENDING);
    let Ok(list) = std::fs::read_to_string(&file) else { return };
    let left: Vec<&str> = list
        .lines()
        .filter(|line| {
            let data = std::path::Path::new(line.trim());
            ours(root, data) && data.exists() && std::fs::remove_dir_all(data).is_err()
        })
        .collect();
    let _ = if left.is_empty() { std::fs::remove_file(&file) } else { std::fs::write(&file, left.join("\n")) };
}

/// WebView2 keeps a profile at `.webview2\EBWebView\<name>`, or at
/// `.webview2-proxy\relay\EBWebView\<name>` for one with a proxy: at least two (three) levels
/// down, so a damaged `webview2_data` naming either `EBWebView` (every profile there) is refused.
fn ours(root: &Path, data: &Path) -> bool {
    crate::inside_at_depth(&root.join(SHARED), data, 2) || crate::inside_at_depth(&root.join(PROXIED), data, 3)
}

/// The folder the sidebar's webview keeps its (empty) data in: wisp's own, so wisp runs from a
/// folder it cannot write to, like Program Files. Not the profiles' shared one, whose browser
/// is started with other options.
pub const SIDEBAR: &str = ".webview2-sidebar";

/// Tell the event loop when a profile's page dies: its renderer or its browser process ended.
/// main.rs then puts the profile to sleep with a message, as on Linux and macOS. GPU, utility
/// and iframe processes are left alone: WebView2 restarts those by itself.
pub fn on_crash(view: &wry::WebView, proxy: tao::event_loop::EventLoopProxy<crate::Msg>, name: String) {
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};
    use wry::WebViewExtWindows;
    let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        // SAFETY: a valid out-pointer for the event's own args, on the UI thread.
        unsafe { args.ProcessFailedKind(&mut kind)? };
        if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
            || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
        {
            let _ = proxy.send_event(crate::Msg::Died(name.clone(), "crashed".to_string()));
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: COM call on the thread that made the webview, as wry makes them.
    if let Err(e) = unsafe { view.webview().add_ProcessFailed(&handler, &mut token) } {
        eprintln!("a crashed page will show blank instead of going to sleep: {e}");
    }
}

/// Hidden profiles stop playing media (see `crate::quiet_media`) and ask WebView2 to use less
/// memory: it then frees caches and may page the background page out.
pub mod quiet {
    use wry::{MemoryUsageLevel, WebViewExtWindows};

    pub fn hidden(view: &wry::WebView) {
        let _ = view.evaluate_script(&crate::quiet_media(true));
        let _ = view.set_memory_usage_level(MemoryUsageLevel::Low);
    }

    pub fn shown(view: &wry::WebView) {
        let _ = view.set_memory_usage_level(MemoryUsageLevel::Normal);
        let _ = view.evaluate_script(&crate::quiet_media(false));
    }

    pub fn trim(_: &std::path::Path) {}
}

/// RAM and CPU of wisp and the WebView2 processes under it (the browser, renderer, GPU and
/// utility processes, all `msedgewebview2.exe`), and the machine's free RAM. Feeds the pool's
/// RAM floor and `--bench`.
pub mod mem {
    use std::collections::{BTreeMap, HashMap};
    use windows::Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE},
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };

    pub const METRIC: &str = "private bytes (the Commit size column in Task Manager's Details tab)";

    /// Every process in wisp's tree: (pid, exe name).
    fn tree() -> Vec<(u32, String)> {
        let (mut parent, mut name) = (HashMap::new(), HashMap::new());
        // SAFETY: a process snapshot walked with a correctly sized entry, then closed.
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Vec::new() };
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snap, &mut entry).is_ok();
            while more {
                parent.insert(entry.th32ProcessID, entry.th32ParentProcessID);
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                name.insert(entry.th32ProcessID, String::from_utf16_lossy(&entry.szExeFile[..len]));
                more = Process32NextW(snap, &mut entry).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        let me = std::process::id();
        // Windows reuses process ids, so a parent id can point at an unrelated newer process and
        // even loop; 64 steps up is far deeper than any real tree.
        let mine = |mut pid: u32| {
            for _ in 0..64 {
                if pid == me {
                    return true;
                }
                match parent.get(&pid) {
                    Some(&up) if up != pid && up != 0 => pid = up,
                    _ => return false,
                }
            }
            false
        };
        // Only wisp and WebView2's processes: a leftover process whose dead parent's id went to
        // wisp would otherwise be counted too.
        name.into_iter()
            .filter(|(pid, exe)| *pid == me || (exe.eq_ignore_ascii_case("msedgewebview2.exe") && mine(*pid)))
            .collect()
    }

    /// Run `read` on a handle to `pid` that may only query it, then close the handle.
    fn query<T>(pid: u32, read: impl FnOnce(HANDLE) -> Option<T>) -> Option<T> {
        // SAFETY: the handle is used only inside `read` and closed right after.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let out = read(handle);
            let _ = CloseHandle(handle);
            out
        }
    }

    fn private_kb(pid: u32) -> Option<u64> {
        query(pid, |handle| {
            let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            // SAFETY: the _EX struct starts with the plain one and `size` says which it is.
            unsafe { GetProcessMemoryInfo(handle, (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), size) }.ok()?;
            Some(counters.PrivateUsage as u64 / 1024)
        })
    }

    pub fn tree_pss_by_name() -> BTreeMap<String, (u32, u64)> {
        let mut by_name = BTreeMap::new();
        for (pid, name) in tree() {
            let Some(kb) = private_kb(pid) else { continue };
            let slot: &mut (u32, u64) = by_name.entry(name).or_default();
            slot.0 += 1;
            slot.1 += kb;
        }
        by_name
    }

    pub fn tree_pss_kb() -> u64 {
        tree_pss_by_name().values().map(|v| v.1).sum()
    }

    /// CPU time the whole tree has used, in hundredths of a second like Linux clock ticks.
    pub fn tree_cpu_ticks() -> u64 {
        let ticks = |pid| {
            query(pid, |handle| {
                let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
                // SAFETY: four valid out-pointers for a handle that may query the process.
                unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
                let hns = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
                Some((hns(kernel) + hns(user)) / 100_000) // 100 ns units to 1/100 s
            })
        };
        tree().into_iter().filter_map(|(pid, _)| ticks(pid)).sum()
    }

    pub fn available_kb() -> u64 {
        let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: a correctly sized struct that Windows fills in.
        match unsafe { GlobalMemoryStatusEx(&mut status) } {
            Ok(()) => status.ullAvailPhys / 1024,
            Err(_) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::{Duration, Instant}};

    #[test]
    fn the_dns_choice_is_written_only_when_no_browser_has_the_folder() {
        use std::{os::windows::fs::OpenOptionsExt, time::Duration};
        let env = std::env::temp_dir().join(format!("wisp-dns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&env);
        let (file, lock) = (env.join("EBWebView").join("Local State"), env.join("EBWebView").join("lockfile"));
        let (url, now) = ("https://1.1.1.1/dns-query", || crate::dns::current(&std::fs::read_to_string(&file).unwrap()));
        assert!(super::set_dns(&env, None, Duration::ZERO));
        assert!(!env.exists(), "nothing chosen: nothing written");
        assert!(super::set_dns(&env, Some(url), Duration::ZERO));
        assert_eq!(now().as_deref(), Some(url));
        // As the browser holds it while it runs.
        let hold = || std::fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(&lock).unwrap();
        let held = hold();
        assert!(super::set_dns(&env, Some(url), Duration::ZERO), "it has it already: no need to wait");
        assert!(!super::set_dns(&env, None, Duration::from_millis(150)));
        assert_eq!(now().as_deref(), Some(url), "not touched while the browser runs");
        let done = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        assert!(super::set_dns(&env, None, Duration::from_secs(5)));
        done.join().unwrap();
        assert_eq!(now(), None);
        std::fs::remove_dir_all(&env).unwrap();
    }

    #[test]
    fn settle_waits_for_the_browser_to_let_go_and_no_longer() {
        let root = std::env::temp_dir().join(format!("wisp-settle-{}", std::process::id()));
        let (dir, env) = (root.join("me"), root.join(SHARED));
        let data = env.join("EBWebView").join("ab12");
        let other = root.join(PROXIED).join(RELAY).join("EBWebView").join("ab12");
        for d in [&dir, &data.join("Network"), &data.join("Local Storage").join("leveldb"), &other] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(dir.join(DATA_FILE), format!("{}\n{}", other.display(), data.display())).unwrap();
        let took = |limit| {
            let start = Instant::now();
            settle(&dir, &env, Duration::from_millis(limit));
            start.elapsed().as_millis()
        };
        assert!(took(3000) < 500, "no files yet: nothing to wait for");
        for file in [data.join("Network").join("Cookies"), data.join("Local Storage").join("leveldb").join("LOCK")] {
            fs::write(&file, "x").unwrap();
            assert!(took(3000) < 500, "nobody has them open");
            let held = fs::File::open(&file).unwrap();
            assert!(took(200) >= 200, "held to the end: the limit counts");
            let free = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                drop(held);
            });
            let ms = took(5000);
            assert!((200..2500).contains(&ms), "let go after 300 ms, waited {ms}");
            free.join().unwrap();
        }
        let _ = fs::remove_dir_all(&root);
    }
}
