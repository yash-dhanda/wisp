//! `wisp --selftest`: end-to-end checks on real webviews in a real window, against a local site.
//! Covers the live pool, address restore, per-profile cookies (isolated and persistent), ad
//! blocking, rename and delete. On macOS it also covers per-profile proxies (HTTP and SOCKS5,
//! with and without a login) against mock proxies; those run first, in `proxy`.
//!
//! It runs from `main()` because AppKit windows need the process's main thread, and libtest
//! (seen on Rust 1.100) runs every test on a thread of its own, even with `--test-threads=1`.
//! GTK takes any thread, so on Linux the same checks also run as an ignored `cargo test`.

use crate::{App, Host, Msg};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};
use tao::{
    event_loop::{EventLoop, EventLoopBuilder},
    window::WindowBuilder,
};

#[cfg(target_os = "macos")]
#[path = "leaktest.rs"]
pub mod leaks;

/// Run every check in a throwaway profile folder under the temp dir, printing `ok  <check>` for
/// each one that passes. Stops at the first failure and returns it as "<check>: <why>". The
/// window and the folder are gone when this returns, pass or fail.
pub fn run(only: &str) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    let _ = only;
    // Before App::new compiles the block list: puts localhost on it, so the ad-block check has a
    // blocked host the local site can serve.
    crate::rules::SELFTEST.store(true, Ordering::Relaxed);
    crate::stores::track();
    let site = Site::start().map_err(|e| format!("setup: local site: {e}"))?;
    let root = std::env::temp_dir().join(format!("wisp-selftest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let event_loop = event_loop();
    let window = WindowBuilder::new()
        .with_title("wisp selftest")
        .build(&event_loop)
        .map_err(|e| format!("setup: window: {e}"))?;
    // In a pool of its own: outside tao's loop nothing else frees what the checks autorelease, and
    // a webview still referenced keeps its data store from being removed below.
    let result = turn(|| match App::new(Host::new(window), event_loop.create_proxy(), root.clone()) {
        Ok(mut app) => {
            app.account.free = true;
            #[cfg(target_os = "macos")]
            let result = match only {
                "leaks" => { settle(800); leaks::checks(&mut app) }
                "look" => { settle(800); look(&mut app, &site) }
                _ => checks(&mut app, &site, &root),
            };
            #[cfg(not(target_os = "macos"))]
            let result = checks(&mut app, &site, &root);
            turn(|| app.close_all());
            settle(300); // let WebKit let go of the closed webviews
            // Delete what is left: on macOS each profile's site data lives outside the folder.
            for name in app.names() {
                let _ = ui(&mut app, &format!("del:{name}"));
            }
            settle(300);
            result
        } // the app and its window close here
        Err(e) => Err(format!("setup: {e}")),
    });
    let _ = fs::remove_dir_all(&root);
    // macOS: the data stores of every profile the checks made, deleted ones too.
    let mut removal = crate::stores::Removal::new();
    while !removal.done() {
        turn(|| settle(100));
    }
    result
}

/// Every check, in order. Same assertions as the window test this replaced.
fn checks(app: &mut App, site: &Site, root: &Path) -> Result<(), String> {
    let live = |app: &App| app.live.keys().cloned().collect::<Vec<_>>().join(",");
    settle(800); // let WebKit compile the block list

    // First, and on webviews of their own: they need nothing from the checks below, and an earlier
    // failure there must not hide them.
    #[cfg(target_os = "macos")]
    proxy::checks(app, site)?;
    #[cfg(target_os = "macos")]
    check("a profile with a proxy sends no UDP past it", || udp_past_the_proxy(app))?;
    #[cfg(target_os = "macos")]
    check("a profile with a proxy hands no address to another device or app", || handed_on(app))?;
    #[cfg(target_os = "macos")]
    check("a proxy given to a used profile is not got round by a connection still open", || open_connection_past_the_proxy(app))?;
    #[cfg(target_os = "macos")]
    check("a proxy given to a used profile holds also when wisp ends while its logins move", || proxy_while_moving(app, root))?;
    #[cfg(target_os = "macos")]
    leaks::checks(app)?;
    #[cfg(target_os = "macos")]
    look(app, site)?;

    check("three profiles load", || {
        // Only the cap decides who sleeps here, not the free-RAM floor of whatever machine runs this.
        ui(app, "floor:0")?;
        ui(app, "max:2")?;
        for (i, name) in ["a", "b", "c"].into_iter().enumerate() {
            turn(|| app.open(name, Some(&site.page(name)))).map_err(|e| format!("open {name}: {e}"))?;
            wait(site, "the page to report its cookie", || site.count("/ck?") == i + 1)?;
            wait(site, "the allowed image", || site.count("/control") == i + 1)?;
        }
        settle(500);
        Ok(())
    })?;
    // Cap is 2, so the least recently shown profile (a) was unloaded.
    check("pool sleeps the least recently shown", || same("awake profiles", live(app), "b,c"))?;
    check("asleep profile keeps its address", || {
        let saved = fs::read_to_string(root.join("a/last_url")).map_err(|e| format!("a/last_url: {e}"))?;
        same("saved address", saved, site.page("a"))
    })?;
    #[cfg(target_os = "linux")]
    check("asleep profile gave back its disk cache", || {
        // WebKit may write the cache back after the first trim; the event loop's next update
        // (here a sync, as after any event) trims again.
        settle(300);
        app.sync("");
        ensure(root.join("b/WebKitCache").exists(), || "an awake profile has no WebKitCache to compare with".into())?;
        ensure(!root.join("a/WebKitCache").exists(), || "a is asleep but kept its WebKitCache".into())?;
        ensure(root.join("a/cookies").exists(), || "a lost its cookies file".into())
    })?;
    check("ad block", || {
        ensure(site.count("/hit") == 0, || format!("the blocked host was requested; the site saw {:?}", site.seen()))
    })?;
    // Every profile arrived with no cookie, although a and b set one on this site.
    check("cookies are per profile", || {
        same("page loads without a cookie", site.seen().iter().filter(|p| *p == "/ck?").count(), 3)
    })?;
    check("waking restores address and cookie", || {
        ui(app, "open:a")?;
        wait(site, "a to reload with its cookie", || site.count("/ck?who%3D%2Fpage-a") == 1)?;
        same("address", app.active_view().and_then(|v| v.url().ok()), Some(site.page("a")))?;
        same("awake profiles", live(app), "a,c")
    })?;
    #[cfg(not(target_os = "macos"))]
    check("Ctrl+K in a page reaches the switcher", || {
        // Page half: wisp's listener takes the key, which also proves the page could post it.
        let page = app.active_view().ok_or("no page is showing")?;
        let taken = ask(
            page,
            "(()=>{const e=new KeyboardEvent('keydown',{key:'k',ctrlKey:true,cancelable:true,bubbles:true});\
             window.dispatchEvent(e);return e.defaultPrevented})()",
        )?;
        same("page listener took the key", taken.as_str(), "true")?;
        // Sidebar half: what the event loop does when that message arrives. c was shown before a.
        app.sync("");
        app.switcher("a");
        let state = ask(&app.ui, "document.activeElement.id+':'+(hiName||'')")?;
        same("find box focused with the previous profile picked", state.as_str(), "\"find:c\"")
    })?;
    // macOS: the shortcuts come from the menu bar, wherever the keyboard is (see `mac::menu`).
    #[cfg(target_os = "macos")]
    check("Cmd+K in the menu bar opens the switcher", || {
        app.sync("");
        turn(|| app.menu("switcher")).map_err(|e| e.to_string())?;
        let state = ask(&app.ui, "document.activeElement.id+':'+(hiName||'')")?;
        same("find box focused with the previous profile picked", state.as_str(), "\"find:c\"")?;
        ensure(turn(|| app.menu("nth2")).map_err(|e| e.to_string())?, || "Cmd+2 did not switch".into())?;
        same("showing", app.active.as_deref(), Some("c"))?;
        ensure(turn(|| app.menu("nth1")).map_err(|e| e.to_string())?, || "Cmd+1 did not switch".into())?;
        same("showing", app.active.as_deref(), Some("a"))
    })?;
    check("Ctrl+digit shows the awake profile in that place", || {
        // Awake are a and c, in that order; a is showing.
        ensure(app.nth("a", 2).map_err(|e| e.to_string())?, || "place 2 did not switch".into())?;
        same("showing", app.active.as_deref(), Some("c"))?;
        ensure(!app.nth("c", 9).map_err(|e| e.to_string())?, || "an empty place switched".into())?;
        ensure(!app.nth("a", 1).map_err(|e| e.to_string())?, || "a hidden page was allowed to switch".into())?;
        ensure(app.nth("c", 1).map_err(|e| e.to_string())?, || "place 1 did not switch".into())?;
        same("showing", app.active.as_deref(), Some("a"))
    })?;
    check("a link or script that wants a new window opens in the same profile", || {
        let page = app.active_view().ok_or("no page is showing")?;
        ask(
            page,
            "(()=>{const a=document.createElement('a');a.href='/page-link';a.target='_blank';\
             document.body.append(a);a.click();return 1})()",
        )?;
        wait(site, "the new-window link to load in this profile", || site.count("/page-link") >= 1)?;
        // A script's window.open can be dropped by WebKit's popup rules (it has no click behind it), so ask again.
        let (asked, last) = (std::cell::Cell::new(0), std::cell::Cell::new(Instant::now()));
        wait(site, "window.open to load in this profile", || {
            if site.count("/page-popup") == 0 && asked.get() < 4 && last.get().elapsed() > Duration::from_secs(2) {
                asked.set(asked.get() + 1);
                last.set(Instant::now());
                if let Some(page) = app.active_view() {
                    let _ = ask(page, "(()=>{window.open('/page-popup');return 1})()");
                }
            }
            site.count("/page-popup") >= 1
        })?;
        same("still one page per profile", live(app), "a,c")
    })?;
    check("each profile looks like its own device and browser", || {
        // The same drawing, read in two profiles: the noise comes from each profile's seed.
        const PROBE: &str = "(()=>{const c=document.createElement('canvas');c.width=120;c.height=40;const x=c.getContext('2d');\
            x.fillStyle='#f60';x.fillRect(0,0,120,40);x.fillStyle='#069';x.font='16px Arial';x.fillText('wisp fp 1.2.3',4,24);\
            const u=c.toDataURL();let h=0;for(let i=0;i<u.length;i++)h=(h*31+u.charCodeAt(i))|0;\
            return [h,navigator.hardwareConcurrency,screen.width,screen.height].join('/')})()";
        let probe = |name: &str| -> Result<String, String> {
            let p = app.live.get(name).ok_or(format!("{name} is not awake"))?;
            ask(&p.view, PROBE)
        };
        let (a, c) = (probe("a")?, probe("c")?);
        ensure(a != c, || format!("a and c look the same to a page: {a}"))?;
        same("a looks the same twice", probe("a")?, a)
    })?;
    check("Ctrl+L and Ctrl+R work from a page", || {
        ensure(!app.page_said("a", "del:a").map_err(|e| e.to_string())?, || "a page word was not ignored".into())?;
        same("a page cannot run sidebar commands", live(app), "a,c")?;
        app.page_said("a", "address").map_err(|e| e.to_string())?;
        same("address box focused", ask(&app.ui, "document.activeElement.id")?.as_str(), "\"url\"")?;
        let before = site.count("/page-popup");
        #[cfg(not(target_os = "macos"))]
        {
            let page = app.active_view().ok_or("no page is showing")?;
            ask(page, "(()=>{window.dispatchEvent(new KeyboardEvent('keydown',{key:'r',ctrlKey:true,cancelable:true}));return 1})()")?;
        }
        #[cfg(target_os = "macos")]
        turn(|| app.menu("reload")).map_err(|e| e.to_string())?;
        wait(site, "the page to reload", || site.count("/page-popup") > before)
    })?;
    check("zoom steps, resets and is kept per profile", || {
        let width = |app: &App| -> Result<f64, String> {
            let page = app.active_view().ok_or("no page is showing")?;
            ask(page, "window.innerWidth")?.parse::<f64>().map_err(|e| e.to_string())
        };
        let normal = width(app)?;
        app.page_said("a", "zoomin").map_err(|e| e.to_string())?;
        app.page_said("a", "zoomin").map_err(|e| e.to_string())?;
        settle(200);
        ensure(width(app)? < normal, || "zooming in did not shrink the page's width in CSS px".into())?;
        same("saved zoom", fs::read_to_string(root.join("a/zoom")).ok(), Some("1.2".to_string()))?;
        // Asleep and awake again: the zoom comes back with the page.
        let loads = site.count("/page-popup");
        ui(app, "close:a")?;
        ui(app, "open:a")?;
        wait(site, "a to wake", || site.count("/page-popup") > loads)?;
        settle(300);
        ensure(width(app)? < normal, || "zoom was lost when the profile slept".into())?;
        app.page_said("a", "zoom0").map_err(|e| e.to_string())?;
        settle(200);
        same("width after reset", width(app)?, normal)
    })?;
    check("find in page selects the next match", || {
        ui(app, "seekf:needle \"one\"")?; // quotes in the text stay text
        ui(app, "seekf:needle")?;
        let page = app.active_view().ok_or("no page is showing")?;
        same("selected text", ask(page, "String(getSelection())")?.as_str(), "\"needle\"")
    })?;
    check("lite mode blocks images and the page still loads", || {
        // a is on /page-popup, whose image comes from its own site: lite blocks it anyway.
        let (images, loads) = (site.count("/control"), site.count("/page-popup"));
        ui(app, "lite:a")?;
        wait(site, "a to reload in lite mode", || site.count("/page-popup") > loads)?;
        settle(500);
        same("images loaded in lite mode", site.count("/control"), images)?;
        let loads = site.count("/page-popup");
        ui(app, "unlite:a")?;
        wait(site, "a to reload with its image", || site.count("/page-popup") > loads && site.count("/control") > images)
    })?;
    check("hidden profiles pause their media and get it back when shown", || {
        let page = app.active_view().ok_or("no page is showing")?;
        same("media check run in the page", ask(page, &fake_media_page())?.as_str(), "\"ok\"")
    })?;
    check("rename moves the folder", || {
        ui(app, "ren:c:z")?;
        ensure(root.join("z").is_dir() && !root.join("c").exists(), || "c was not moved to z".into())?;
        same("awake profiles", live(app), "a")
    })?;
    check("delete removes the folder", || {
        settle(300); // a real click comes turns later, once WebKit has let go of z's old webview
        ui(app, "del:z")?;
        ensure(!root.join("z").exists(), || "z is still on disk".into())?;
        same("profiles", app.names(), ["a", "b"])
    })?;
    // WebKitGTK's network process outlives the webview and writes `storage` back at the old
    // path; neither a rename nor a delete of an awake profile may leave that behind as a profile.
    check("deleting an awake profile leaves no ghost", || {
        ui(app, "del:a")?;
        settle(600);
        same("profiles", app.names(), ["b"])
    })
}

/// What a page can measure is the profile's own in its frames too, and a site has to ask for the camera.
#[cfg(target_os = "macos")]
fn look(app: &mut App, site: &Site) -> Result<(), String> {
    use wry::WebViewExtMacOS;
    // The checks after this one count what the site was asked.
    let site = Site::start().map_err(|e| format!("setup: {e}, beside {}", site.port))?;
    turn(|| app.open("look", Some(&site.page("look")))).map_err(|e| e.to_string())?;
    wait(&site, "the page", || site.count("/ck?") == 1)?;
    let seed = crate::fingerprint::seed(&app.root.join("look")).map_err(|e| e.to_string())?;
    let t = crate::fingerprint::traits(&seed);
    let want = format!("\"{} {} {} {}\"", t.cores, t.memory, t.screen.0, t.screen.1);
    const SEES: &str = "(w=>[w.navigator.hardwareConcurrency,w.navigator.deviceMemory,w.screen.width,w.screen.height].join(' '))";
    let view = |app: &App| app.live.get("look").map(|l| l.view.webview()).ok_or("the profile is not awake".to_string());
    check("a frame sees the same device as its page", || {
        let page = &app.live.get("look").ok_or("the profile is not awake")?.view;
        same("the page", ask(page, &format!("{SEES}(window)"))?, want.clone())?;
        ask(page, "(()=>{window.F={};for(const [k,a] of [['blank',{}],['srcdoc',{srcdoc:'<p>x'}],['site',{src:'/page-frame'}]])\
                   {const f=document.createElement('iframe');Object.assign(f,a);document.body.append(f);F[k]=f;\
                   if(k==='blank')window.FIRST=[f.contentWindow.navigator.hardwareConcurrency,f.contentWindow.screen.width].join(' ')}return 1})()")?;
        settle(800);
        same("a blank frame, at once", ask(page, "FIRST")?, format!("\"{} {}\"", t.cores, t.screen.0))?;
        for kind in ["blank", "srcdoc", "site"] {
            same(&format!("a {kind} frame"), ask(page, &format!("{SEES}(F.{kind}.contentWindow)"))?, want.clone())?;
        }
        Ok(())
    })?;
    check("workers and a canvas off the page are the profile's own too", || {
        turn(|| app.open("look2", Some(&site.page("look2")))).map_err(|e| e.to_string())?;
        wait(&site, "the second page", || site.count("/ck?") == 2)?;
        let mut pictures = Vec::new();
        for name in ["look", "look2"] {
            let t = crate::fingerprint::traits(&crate::fingerprint::seed(&app.root.join(name)).map_err(|e| e.to_string())?);
            let page = &app.live.get(name).ok_or("the profile is not awake")?.view;
            ask(page, include_str!("looktest.js"))?;
            wait(&site, "the workers", || ask(page, "'n: '+Object.keys(W).length").is_ok_and(|n| n == "\"n: 11\""))
                .map_err(|e| format!("{e}; {}", ask(page, "JSON.stringify(W)").unwrap_or_default()))?;
            let said = |k: &str| ask(page, &format!("W.{k}"));
            let own = said("page")?;
            ensure(own.starts_with(&format!("\"{} {} ", t.cores, t.memory)), || format!("{name}: the page is {own}"))?;
            for kind in ["blob", "object", "module", "data", "base64", "nested", "gone"] {
                let (theirs, unread) = (said(kind)?, format!("{} unread\"", own.rsplit_once(' ').map_or("", |p| p.0)));
                let fits = theirs == own || ["data", "base64"].contains(&kind) && theirs == unread || kind == "gone" && theirs.contains("rror");
                ensure(fits, || format!("{name}: a {kind} worker is {theirs}, expected {own}"))?;
            }
            same("a worker with a name", said("named")?.as_str(), "\"n true undefined\"")?;
            same("Worker", said("kind")?.as_str(), "\"true true true Worker 1 true true\"")?;
            same("Worker without new", said("call")?.as_str(), "\"TypeError\"")?;
            pictures.push(own.split(' ').skip(2).map(str::to_string).collect::<Vec<_>>());
        }
        for way in 0..2 {
            ensure(pictures[0][way] != pictures[1][way], || format!("both profiles draw the same: {pictures:?}"))?;
        }
        ui(app, "del:look2")
    })?;
    check("a site has to ask for the camera and microphone", || {
        use objc2::{msg_send, rc::Retained, runtime::{AnyObject, NSObject}};
        let view = view(app)?;
        // WKMediaCaptureType: camera, microphone, both. WKPermissionDecision: 0 lets WebKit ask the user, 1 grants.
        for kind in 0..3isize {
            let told = std::rc::Rc::new(std::cell::Cell::new(-1));
            let hear = told.clone();
            let done = block2::RcBlock::new(move |answer: isize| hear.set(answer));
            let unused = NSObject::new();
            // SAFETY: on the main thread; the message WebKit sends, whose origin and frame wry does not read.
            unsafe {
                let delegate: Retained<AnyObject> = msg_send![&*view, UIDelegate];
                let _: () = msg_send![&*delegate, webView: &*view, requestMediaCapturePermissionForOrigin: &*unused, initiatedByFrame: &*unused, type: kind, decisionHandler: &*done];
            }
            same(&format!("kind {kind}: the answer"), told.get(), 0)?;
        }
        Ok(())
    })?;
    check("a link, form or script that wants another window gets this one, and one that names a frame gets the frame", || {
        // (what it is, the page's part, the address it leads to, whether the whole page goes there)
        const FRAME: &str = "const f=document.createElement('iframe');f.name='box';f.src='/page-box';f.onload=()=>{f.onload=null;const d=f.contentDocument;";
        const WAYS: [(&str, &str, bool); 13] = [
            ("a link", "document.body.innerHTML='<a target=_blank href=GO>x</a>';document.querySelector('a').click()", true),
            ("a link under <base target>", "document.body.innerHTML='<base target=_blank><a href=GO>x</a>';document.querySelector('a').click()", true),
            ("a link in a shadow tree", "const s=document.body.attachShadow({mode:'open'});s.innerHTML='<a target=_blank href=GO>x</a>';s.querySelector('a').click()", true),
            ("a form", "document.body.innerHTML='<form target=_blank action=GO><button>x</button></form>';document.querySelector('button').click()", true),
            ("a button's own target", "document.body.innerHTML='<form action=GO><button formtarget=_blank>x</button></form>';document.querySelector('button').click()", true),
            ("a form sent by a script", "document.body.innerHTML='<form target=_blank action=GO></form>';document.querySelector('form').submit()", true),
            ("a link that is not on the page", "const a=document.createElement('a');a.target='_blank';a.href='GO';a.click()", true),
            ("window.open", "window.open('GO')", true),
            ("a frame's link", "FRAMEd.body.innerHTML='<a target=_blank href=GO>x</a>';d.querySelector('a').click()}", true),
            ("a frame's window.open", "FRAMEf.contentWindow.open('GO')}", true),
            ("a link to a frame", "FRAMEdocument.body.insertAdjacentHTML('beforeend','<a id=l target=box href=GO>x</a>');document.getElementById('l').click()}", false),
            ("a form to a frame", "FRAMEdocument.body.insertAdjacentHTML('beforeend','<form target=box action=GO><button id=l>x</button></form>');document.getElementById('l').click()}", false),
            ("window.open of a frame", "FRAMEwindow.open('GO','box')}", false),
        ];
        let mut wrong = Vec::new();
        for (n, (what, how, whole)) in WAYS.into_iter().enumerate() {
            let (home, go) = (site.page(&format!("w{n}-home")), format!("/page-w{n}-there"));
            let loads = site.seen().len();
            turn(|| app.live["look"].view.load_url(&home)).map_err(|e| e.to_string())?;
            wait(&site, "the page", || site.seen()[loads..].iter().any(|p| p.starts_with("/ck")))?;
            settle(150);
            let page = &app.live["look"].view;
            let (body, end) = how.strip_prefix("FRAME").map_or((how.to_string(), ""), |rest| (format!("{FRAME}{rest}"), ";document.body.append(f)"));
            ask(page, &format!("(()=>{{{}{end};return 1}})()", body.replace("GO", &go)))?;
            let there = Instant::now() + Duration::from_secs(3);
            while site.count(&go) == 0 && Instant::now() < there {
                settle(50);
            }
            settle(300);
            let at = page.url().unwrap_or_default();
            if site.count(&go) == 0 {
                wrong.push(format!("{what} went nowhere"));
            } else if at.contains(&go) != whole {
                wrong.push(format!("{what} ended with the page at {at}"));
            }
        }
        // Another site's frame (an ad) that asks for a window without a click does not take the page along.
        let home = site.page("ad-home");
        let loads = site.seen().len();
        turn(|| app.live["look"].view.load_url(&home)).map_err(|e| e.to_string())?;
        wait(&site, "the page", || site.seen()[loads..].iter().any(|p| p.starts_with("/ck")))?;
        settle(150);
        let page = &app.live["look"].view;
        let ad = format!("<script>open('{}');new Image().src='{}'</script>", site.page("ad-there"), site.page("ad-ran"));
        ask(page, &format!("(()=>{{const f=document.createElement('iframe');f.src='data:text/html,'+encodeURIComponent({ad:?});document.body.append(f);return 1}})()"))?;
        wait(&site, "the ad", || site.count("/page-ad-ran") > 0)?;
        settle(500);
        if site.count("/page-ad-there") > 0 || !page.url().is_ok_and(|u| u.contains("ad-home")) {
            wrong.push("an ad's frame took the page along without a click".to_string());
        }
        ensure(wrong.is_empty(), || wrong.join("; "))
    })?;
    ui(app, "del:look")
}

/// WebRTC and WebTransport send UDP from this Mac's own address, around any proxy. A profile without
/// one is heard after: a count of nothing means nothing otherwise. No page comes from the network.
#[cfg(target_os = "macos")]
fn udp_past_the_proxy(app: &mut App) -> Result<(), String> {
    use std::{net::UdpSocket, sync::atomic::AtomicUsize};
    // Sends nothing: it only asks which address this Mac would send from.
    let probe = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    if probe.connect("192.0.2.1:9").is_err() {
        println!("--  not checked: this Mac has no network address");
        return Ok(());
    }
    let socket = UdpSocket::bind((probe.local_addr().map_err(|e| e.to_string())?.ip(), 0)).map_err(|e| e.to_string())?;
    let at = socket.local_addr().map_err(|e| e.to_string())?;
    let heard = Arc::new(AtomicUsize::new(0));
    let count = heard.clone();
    thread::spawn(move || {
        while socket.recv_from(&mut [0u8; 2048]).is_ok() {
            count.fetch_add(1, Ordering::Relaxed);
        }
    });
    let send = format!(
        "(()=>{{const at='{at}';const had=typeof RTCPeerConnection+' '+typeof WebTransport;\
         try{{const a=new RTCPeerConnection({{iceServers:[{{urls:'stun:'+at}}]}});a.createDataChannel('x');a.createOffer().then(o=>a.setLocalDescription(o))}}catch(e){{}}\
         try{{new WebTransport('https://'+at+'/').ready.catch(()=>{{}})}}catch(e){{}}return had}})()"
    );
    // `name`'s page, awake, is made a secure one (WebTransport wants that) and tries both.
    let try_in = |app: &mut App, name: &str, proxy: &str| -> Result<String, String> {
        ui(app, &format!("newprofile:{name}\t{proxy}"))?;
        let view = &app.live.get(name).ok_or("the profile did not wake")?.view;
        settle(300);
        ensure(turn(|| crate::mac::storage::blank(view, "https://wisp-udp-test.invalid/")), || "no page".into())?;
        settle(1000);
        ask(view, &send)
    };
    // The proxied one first: nothing else has sent anything yet, so every packet is its own. Nobody
    // answers at this proxy, and nothing has to come from it.
    let had = try_in(app, "udp-proxied", "http\t127.0.0.1\t1\t\t")?;
    settle(5000);
    let sent = heard.load(Ordering::Relaxed);
    ui(app, "del:udp-proxied")?;
    ensure(sent == 0, || format!("{sent} UDP packets went around the proxy ({had})"))?;
    same("what the proxied page has", had.as_str(), "\"undefined undefined\"")?;
    let had = try_in(app, "udp-bare", "none\t\t\t\t")?;
    settle(3000);
    ensure(heard.load(Ordering::Relaxed) > 0, || format!("a profile without a proxy was not heard ({had})"))?;
    ui(app, "del:udp-bare")
}

/// AirPlay, the right-click menu, Services, app links and other apps' schemes all give an address (or the
/// page's words) to something that connects its own way. A profile without a proxy keeps every one.
#[cfg(target_os = "macos")]
fn handed_on(app: &mut App) -> Result<(), String> {
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::AnyObject, runtime::NSObject};
    use objc2_app_kit::{NSEvent, NSMenu, NSMenuItem, NSUserInterfaceItemIdentification};
    use objc2_foundation::{NSString, NSURL, NSURLRequest};
    use wry::WebViewExtMacOS;

    // What the navigation delegate reads of a WKNavigationAction, which cannot be made by hand.
    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Retained<NSURLRequest>]
        struct Action;
        impl Action {
            #[unsafe(method_id(request))]
            fn request(&self) -> Retained<NSURLRequest> {
                self.ivars().clone()
            }
        }
    );

    const UNSAFE: [&str; 9] = ["SearchWeb", "ShareMenu", "LookUp", "Translate", "RevealImage", "WritingTools", "Summarize", "Proofread", "Rewrite"];
    const SAFE: [&str; 4] = ["Copy", "Paste", "OpenLink", "CopyLink"];
    // (address, what WebKit is told without a proxy, and with one). 1 is "allow", which also opens the
    // app that claims the address; 3 is WebKit's "allow, but no app"; 0 is "cancel".
    const GOING: [(&str, isize, isize); 7] = [
        ("https://example.invalid/a", 1, 3),
        ("http://example.invalid/a", 1, 3),
        ("about:blank", 1, 3),
        ("data:text/plain,a", 1, 3),
        ("mailto:a@example.invalid", 1, 0),
        ("zoommtg://example.invalid/join", 1, 0),
        ("x-apple.systempreferences:a", 1, 0),
    ];

    let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
    for (name, proxy, proxied) in [("hand-proxied", "http\t127.0.0.1\t1\t\t", true), ("hand-bare", "none\t\t\t\t", false)] {
        ui(app, &format!("newprofile:{name}\t{proxy}"))?;
        settle(500);
        let view = app.live.get(name).ok_or("the profile did not wake")?.view.webview();
        turn(|| {
            // SAFETY: on the main thread; plain getters and messages WebKit and AppKit send themselves.
            unsafe {
                let air = view.configuration().allowsAirPlayForMediaPlayback();
                same(&format!("{name}: AirPlay"), air, !proxied)?;

                let menu = NSMenu::new(mtm);
                for id in UNSAFE.iter().chain(&SAFE) {
                    let item = NSMenuItem::new(mtm);
                    item.setIdentifier(Some(&NSString::from_str(&format!("WKMenuItemIdentifier{id}"))));
                    menu.addItem(&item);
                }
                let _: () = msg_send![&*view, willOpenMenu: &*menu, withEvent: std::ptr::null::<NSEvent>()];
                let left: Vec<String> = menu
                    .itemArray()
                    .iter()
                    .filter_map(|i| i.identifier())
                    .map(|i| i.to_string().replace("WKMenuItemIdentifier", ""))
                    .collect();
                let want: Vec<&str> = if proxied { SAFE.to_vec() } else { UNSAFE.iter().chain(&SAFE).copied().collect() };
                same(&format!("{name}: right-click menu"), left, want)?;

                // Services: AppKit asks who can give the selected text.
                let text = NSString::from_str("public.utf8-plain-text");
                let none: Option<&NSString> = None;
                let giver: Option<Retained<AnyObject>> = msg_send![&*view, validRequestorForSendType: &*text, returnType: none];
                if proxied {
                    ensure(giver.is_none(), || format!("{name}: Services can take the selected text"))?;
                }

                let delegate: Retained<AnyObject> = msg_send![&*view, navigationDelegate];
                for (address, bare, held) in GOING {
                    let url = NSURL::URLWithString(&NSString::from_str(address)).ok_or("setup: bad address")?;
                    let action = Action::alloc(mtm).set_ivars(NSURLRequest::requestWithURL(&url));
                    let action: Retained<Action> = msg_send![super(action), init];
                    let told = std::rc::Rc::new(std::cell::Cell::new(-1));
                    let hear = told.clone();
                    let done = block2::RcBlock::new(move |policy: isize| hear.set(policy));
                    let _: () = msg_send![&*delegate, webView: &*view, decidePolicyForNavigationAction: &*action, decisionHandler: &*done];
                    same(&format!("{name}: going to {address}"), told.get(), if proxied { held } else { bare })?;
                }
            }
            Ok::<(), String>(())
        })?;
        ui(app, &format!("del:{name}"))?;
    }
    Ok(())
}

/// macOS gives the profile a new data store first and saves the proxy then, which takes a while. What
/// is on disk meanwhile is all a next start has.
#[cfg(target_os = "macos")]
fn proxy_while_moving(app: &mut App, root: &Path) -> Result<(), String> {
    use crate::network;
    let kept = std::mem::replace(&mut app.keeps_store, false);
    ui(app, "newprofile:moving\tnone\t\t\t\t")?;
    settle(500);
    ui(app, "netset:moving\thttp\t127.0.0.1\t1\t\t")?;
    let dir = root.join("moving");
    let (moving, then) = (app.sharing.busy(), network::load_checked(&dir));
    // No events arrive here: each step gives up on one site, until the move is done.
    for _ in 0..500 {
        if !app.sharing.busy() {
            break;
        }
        let _ = turn(|| app.share_step()); // it says what could not be brought along, which is not asked about here
        settle(20);
    }
    app.keeps_store = kept;
    ensure(moving, || "nothing was moved, so this shows nothing".into())?;
    ensure(!then.as_ref().is_ok_and(|p| !p.is_on()), || "a start now would open it without the proxy".into())?;
    ensure(network::load_checked(&dir).is_ok_and(|p| p.is_on()), || "the proxy was not saved in the end".into())?;
    ui(app, "del:moving")
}

/// A new proxy must not be got round by the connections a profile already has open. The site is asked
/// for by this Mac's own network name (WebKit never proxies 127.0.0.1 or its own bare address) and keeps
/// its connections, as real ones do. The proxy only hangs up, so anything the site hears went round it.
#[cfg(target_os = "macos")]
fn open_connection_past_the_proxy(app: &mut App) -> Result<(), String> {
    let name = std::process::Command::new("scutil").args(["--get", "LocalHostName"]).output().map_err(|e| e.to_string())?;
    let listener = TcpListener::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let at = format!("{}.local:{port}", String::from_utf8_lossy(&name.stdout).trim());
    let heard: Arc<Mutex<Vec<String>>> = Default::default();
    let seen = heard.clone();
    thread::spawn(move || {
        for mut c in listener.incoming().flatten() {
            let seen = seen.clone();
            thread::spawn(move || {
                let mut b = [0u8; 4096];
                while let Ok(n @ 1..) = c.read(&mut b) {
                    seen.lock().unwrap().push(String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or("").to_string());
                    let reply = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok";
                    if c.write_all(reply.as_bytes()).is_err() {
                        break;
                    }
                }
            });
        }
    });
    let proxy = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let through = proxy.local_addr().map_err(|e| e.to_string())?.port();
    let asked: Arc<Mutex<Vec<String>>> = Default::default();
    let log = asked.clone();
    thread::spawn(move || {
        for mut c in proxy.incoming().flatten() {
            let mut b = [0u8; 4096];
            if let Ok(n @ 1..) = c.read(&mut b) {
                log.lock().unwrap().push(String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or("").to_string());
            }
        }
    });
    let load = |app: &mut App, leg: &str| -> Result<usize, String> {
        let opened = turn(|| app.open("kept", None)).map_err(|e| e.to_string());
        settle(1000);
        if let Some(p) = app.live.get("kept") {
            p.view.load_url(&format!("http://{at}/{leg}")).map_err(|e| e.to_string())?;
        }
        settle(3000);
        let count = heard.lock().unwrap().iter().filter(|l| l.contains(&format!("/{leg} "))).count();
        opened.map(|()| count)
    };
    ui(app, "newprofile:kept\tnone\t\t\t\t")?;
    same("requests with no proxy", load(app, "bare")?, 1)?;
    // As wisp itself does it: the profile gets a new data store, and its logins go along.
    let kept = std::mem::replace(&mut app.keeps_store, false);
    ui(app, &format!("netset:kept\thttp\t127.0.0.1\t{through}\t\t"))?;
    // No events arrive here: each step gives up on one site, until the move is done.
    for _ in 0..500 {
        if !app.sharing.busy() {
            break;
        }
        let _ = turn(|| app.share_step()); // what could not be brought along is not asked about here
        settle(20);
    }
    app.keeps_store = kept;
    same("requests that went round the new proxy", load(app, "proxied")?, 0)?;
    let asked = asked.lock().unwrap().clone();
    if !asked.iter().any(|l| l.to_lowercase().contains(&at.to_lowercase())) {
        return Err(format!("the proxy was not asked for the plain http page, only {asked:?}"));
    }
    ui(app, "del:kept")
}

/// Evaluate `js` in `view` and return its JSON result, running the main loop until it arrives.
/// Asked again every second: WebKit drops a script that lands while the page is still loading.
fn ask(view: &wry::WebView, js: &str) -> Result<String, String> {
    let answer = Arc::new(Mutex::new(None));
    for _ in 0..8 {
        let slot = answer.clone();
        view.evaluate_script_with_callback(js, move |json| *slot.lock().unwrap() = Some(json)).map_err(|e| e.to_string())?;
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            if let Some(json) = answer.lock().unwrap().take() {
                return Ok(json);
            }
            pump();
        }
    }
    Err(format!("no answer from the page to {js}"))
}

/// Run one check: print `ok  <name>` if it passes, else fail with "<name>: <why>".
fn check(name: &str, body: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    body().map_err(|why| format!("{name}: {why}"))?;
    println!("ok  {name}");
    Ok(())
}

fn ensure(holds: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if holds { Ok(()) } else { Err(why()) }
}

fn same<A: PartialEq<B> + std::fmt::Debug, B: std::fmt::Debug>(what: &str, got: A, want: B) -> Result<(), String> {
    ensure(got == want, || format!("{what} is {got:?}, expected {want:?}"))
}

/// Send a sidebar command, as a click in the sidebar would.
fn ui(app: &mut App, msg: &str) -> Result<(), String> {
    turn(|| app.on_ui(msg)).map_err(|e| format!("{msg}: {e}"))
}

/// One turn of the real event loop. On macOS each turn runs in an autorelease pool, and a
/// closed webview is only freed when that pool drains; until then WebKit also refuses to
/// delete the profile's site data. tao's loop never runs here, so drain one per turn as it would.
#[cfg(target_os = "macos")]
fn turn<R>(f: impl FnOnce() -> R) -> R {
    objc2::rc::autoreleasepool(|_| f())
}

#[cfg(target_os = "linux")]
fn turn<R>(f: impl FnOnce() -> R) -> R {
    f()
}

/// Run the platform's main loop until `done` holds; fail after 15 s.
fn wait(site: &Site, what: &str, done: impl Fn() -> bool) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(15);
    while !done() {
        if Instant::now() >= end {
            return Err(format!("timed out waiting for {what}; the site saw {:?}", site.seen()));
        }
        pump();
    }
    Ok(())
}

/// Run the platform's main loop for `ms` milliseconds.
fn settle(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        pump();
    }
}

/// Run the main loop until `done` holds.
#[cfg(target_os = "macos")]
fn wait_until(mut done: impl FnMut() -> bool) {
    while !done() {
        pump();
    }
}

/// Local site that records every path it is asked for. Each page reports the cookie it arrived
/// with, sets one, and embeds an image from a blocked host (localhost) and an allowed one
/// (127.0.0.1).
struct Site {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Site {
    fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let site = Self { port: listener.local_addr()?.port(), seen: Default::default() };
        if let Ok(v6) = TcpListener::bind(("::1", site.port)) {
            site.serve(v6); // "localhost" may resolve to ::1 first
        }
        site.serve(listener);
        Ok(site)
    }

    /// Answer on a thread of its own until the process ends, each connection on one more: a
    /// connection that WebKit opens ahead of its request, or a tunnel that carries no HTTP at all,
    /// must not hold up the next one.
    fn serve(&self, listener: TcpListener) {
        let (seen, port) = (self.seen.clone(), self.port);
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let seen = seen.clone();
                thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let path = String::from_utf8_lossy(&buf[..n]).split_whitespace().nth(1).unwrap_or("").to_string();
                    let body = if path.starts_with("/page") {
                        format!(
                            "<p>wisp needle one</p><p>wisp needle two</p>\
                             <img src='http://localhost:{port}/hit'><img src='http://127.0.0.1:{port}/control'>\
                             <script>new Image().src='/ck?'+encodeURIComponent(document.cookie);\
                             document.cookie='who='+location.pathname+';max-age=3600'</script>"
                        )
                    } else if path.starts_with("/proxied-page") {
                        // The image is on a loopback address on purpose: it shows whether WebKit
                        // sends loopback through a profile's proxy (see `proxy::checks`).
                        format!("<p>wisp proxy test</p><img src='http://127.0.0.1:{port}/proxied-image'>")
                    } else {
                        String::new()
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    seen.lock().unwrap().push(path);
                });
            }
        });
    }

    fn page(&self, name: &str) -> String {
        format!("http://127.0.0.1:{}/page-{name}", self.port)
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn count(&self, prefix: &str) -> usize {
        self.seen.lock().unwrap().iter().filter(|p| p.starts_with(prefix)).count()
    }
}

/// GTK accepts any thread, so the same checks can also run inside libtest.
#[cfg(target_os = "linux")]
fn event_loop() -> EventLoop<Msg> {
    use tao::platform::unix::EventLoopBuilderExtUnix;
    EventLoopBuilder::<Msg>::with_user_event().with_any_thread(true).build()
}

/// AppKit: main thread only (tao panics, saying so, anywhere else).
#[cfg(target_os = "macos")]
fn event_loop() -> EventLoop<Msg> {
    EventLoopBuilder::<Msg>::with_user_event().build()
}

/// Handle whatever the GTK loop has ready, then pause briefly. tao's own loop never runs here.
#[cfg(target_os = "linux")]
fn pump() {
    while gtk::events_pending() {
        gtk::main_iteration_do(false);
    }
    thread::sleep(Duration::from_millis(5));
}

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const std::ffi::c_void;
    fn CFRunLoopRunInMode(mode: *const std::ffi::c_void, seconds: f64, return_after_source_handled: u8) -> i32;
}

/// Run the main run loop for up to 5 ms: WebKit's replies and the main dispatch queue are
/// served there. tao's own loop never runs here.
#[cfg(target_os = "macos")]
fn pump() {
    // SAFETY: runs the calling thread's run loop in CoreFoundation's own default mode; nothing
    // else is required. That thread is the main one: tao refuses to build its loop elsewhere.
    turn(|| unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.005, 1) });
}

/// A page with a playing video, a paused audio, a call's video and a same-origin iframe with
/// a playing audio. `HIDDEN` and `SHOWN` are replaced by the scripts wisp runs.
const FAKE_PAGE: &str = r#"(() => {
  const fail = msg => { throw new Error(msg) };
  const media = (localName, paused, srcObject = null) => ({
    localName, paused, srcObject, dataset: {},
    pause() { this.paused = true },
    play() { this.paused = false; return Promise.resolve() },
  });
  const page = (items, frames) => ({
    defaultView: { listeners: [], addEventListener(type, fn, capture) { this.listeners.push({ type, fn, capture }) } },
    querySelectorAll: sel => ({
      'video, audio': items,
      '[data-wisp-paused]': items.filter(m => 'wispPaused' in m.dataset),
      'iframe, frame': frames,
    })[sel] ?? fail('unexpected selector ' + sel),
  });
  const video = media('video', false), audio = media('audio', true);
  const call = media('video', false, { getTracks: () => [] }), inner = media('audio', false);
  const items = [video, audio, call];
  const document = page(items, [{ contentDocument: page([inner], []) }, { contentDocument: null }]);
  const listeners = document.defaultView.listeners;
  const play = (m, isTrusted = true) => { m.paused = false; listeners[0].fn({ type: 'play', target: m, isTrusted }) };

  HIDDEN;
  if (!video.paused || !inner.paused) fail('playing media is paused, in iframes too');
  if (call.paused) fail('a call keeps playing');
  if ('wispPaused' in audio.dataset) fail('media the page had paused is not marked');
  const [first] = listeners;
  if (listeners.length !== 1 || first.type !== 'play' || first.capture !== true) fail('one capture-phase play listener');
  const late = media('video', true), fake = media('audio', true);
  items.push(late, fake);
  play(late);
  if (!late.paused) fail('media started while hidden is paused');
  play(fake, false);
  if (fake.paused) fail('a synthetic play event is ignored');
  fake.paused = true;
  HIDDEN;
  if (listeners.length !== 1) fail('the listener is added once');

  SHOWN;
  if (video.paused || inner.paused || late.paused) fail('what wisp paused plays again');
  if (!audio.paused || !fake.paused) fail('what the page paused stays paused');
  if (items.some(m => 'wispPaused' in m.dataset)) fail('the marks are gone');
  const next = media('video', true);
  play(next);
  if (next.paused) fail('shown pages play freely');
  return 'ok';
})()"#;

/// `FAKE_PAGE` with wisp's hide and show scripts in it: run in a page, it returns `"ok"`.
pub fn fake_media_page() -> String {
    FAKE_PAGE.replace("HIDDEN", &crate::quiet_media(true)).replace("SHOWN", &crate::quiet_media(false))
}

/// The proxy checks (macOS): real webviews on data stores of their own, behind mock proxies.
#[cfg(target_os = "macos")]
mod proxy {
    use super::{Site, ask, check, ensure, pump, same, settle, turn, ui};
    use crate::{
        App,
        mac::proxy::apply,
        network::{self, Kind, Proxy},
    };
    use objc2::{
        MainThreadMarker, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::{AnyObject, NSObject},
    };
    use objc2_foundation::{NSArray, NSUUID};
    use objc2_web_kit::WKWebsiteDataStore;
    use std::{
        cell::RefCell,
        fs,
        io::{self, Read, Write},
        net::{Shutdown, TcpListener, TcpStream},
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
        thread,
        time::{Duration, Instant},
    };
    use wry::{WebView, WebViewBuilder, WebViewBuilderExtDarwin, WebViewExtDarwin, WebViewExtMacOS};

    /// A host name that exists nowhere: only the mock proxies know it, and tunnel it to the local site.
    const HOST: &str = "wisp-proxy-test.invalid";

    #[derive(Clone, Copy)]
    enum Speaks {
        /// HTTP CONNECT, asking for this user name and password (Basic, answered to a 407) if given.
        Http(Option<(&'static str, &'static str)>),
        /// SOCKS5, asking for this user name and password if given.
        Socks5(Option<(&'static str, &'static str)>),
    }

    /// A proxy on 127.0.0.1 that records what it is asked, then tunnels every target to the local site.
    struct Mock {
        port: u16,
        seen: Arc<Mutex<Vec<String>>>,
    }

    impl Mock {
        fn start(speaks: Speaks, site: u16) -> io::Result<Self> {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let (port, seen) = (listener.local_addr()?.port(), Arc::new(Mutex::new(Vec::new())));
            let log = seen.clone();
            thread::spawn(move || {
                for client in listener.incoming().flatten() {
                    let log = log.clone();
                    thread::spawn(move || drop(serve(client, speaks, site, &log)));
                }
            });
            Ok(Self { port, seen })
        }

        fn seen(&self) -> Vec<String> {
            self.seen.lock().unwrap().clone()
        }

        fn count(&self, prefix: &str) -> usize {
            self.seen.lock().unwrap().iter().filter(|p| p.starts_with(prefix)).count()
        }
    }

    fn base64(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        bytes
            .chunks(3)
            .flat_map(|c| {
                let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
                (0..4).map(move |i| if i <= c.len() { DIGITS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
            })
            .collect()
    }

    /// One client: the proxy handshake, noted in `log` (never the password), then the tunnel.
    fn serve(mut client: TcpStream, speaks: Speaks, site: u16, log: &Mutex<Vec<String>>) -> io::Result<()> {
        client.set_read_timeout(Some(Duration::from_secs(20)))?;
        let note = |what: String| log.lock().unwrap().push(what);
        match speaks {
            Speaks::Http(login) => loop {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") && head.len() < 16384 {
                    let mut byte = [0u8];
                    client.read_exact(&mut byte)?;
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let first = head.lines().next().unwrap_or("");
                let Some(target) = first.strip_prefix("CONNECT ").and_then(|r| r.split_whitespace().next()) else {
                    note(format!("other {first}"));
                    return client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
                };
                if let Some((user, pass)) = login {
                    let offered = head
                        .lines()
                        .find_map(|l| l.strip_prefix("Proxy-Authorization: Basic "))
                        .map(|b| b.trim().to_string());
                    if offered.as_deref() != Some(&base64(format!("{user}:{pass}").as_bytes())) {
                        note(format!("407 {}", if offered.is_some() { "wrong login" } else { "no login yet" }));
                        client.write_all(
                            b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"wisp\"\r\nContent-Length: 0\r\n\r\n",
                        )?;
                        continue; // the client may try again on this connection
                    }
                }
                note(format!("connect {target}"));
                client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
                break;
            },
            Speaks::Socks5(login) => {
                let mut hello = [0u8; 2];
                client.read_exact(&mut hello)?;
                let mut methods = vec![0u8; hello[1] as usize];
                client.read_exact(&mut methods)?;
                let want = if login.is_some() { 2 } else { 0 };
                if hello[0] != 5 || !methods.contains(&want) {
                    note(format!("no method {methods:?}"));
                    return client.write_all(&[5, 0xff]);
                }
                client.write_all(&[5, want])?;
                if let Some((user, pass)) = login {
                    let mut head = [0u8; 2]; // version 1, user name length
                    client.read_exact(&mut head)?;
                    let mut name = vec![0u8; head[1] as usize];
                    client.read_exact(&mut name)?;
                    let mut len = [0u8];
                    client.read_exact(&mut len)?;
                    let mut word = vec![0u8; len[0] as usize];
                    client.read_exact(&mut word)?;
                    let ok = name == user.as_bytes() && word == pass.as_bytes();
                    note(format!("login {} {}", if ok { "ok" } else { "refused" }, String::from_utf8_lossy(&name)));
                    client.write_all(&[1, u8::from(!ok)])?;
                    if !ok {
                        return Ok(());
                    }
                }
                let mut request = [0u8; 4]; // version, command, reserved, address type
                client.read_exact(&mut request)?;
                let host = match request[3] {
                    1 => {
                        let mut ip = [0u8; 4];
                        client.read_exact(&mut ip)?;
                        std::net::Ipv4Addr::from(ip).to_string()
                    }
                    3 => {
                        let mut len = [0u8];
                        client.read_exact(&mut len)?;
                        let mut name = vec![0u8; len[0] as usize];
                        client.read_exact(&mut name)?;
                        String::from_utf8_lossy(&name).into_owned()
                    }
                    4 => {
                        let mut ip = [0u8; 16];
                        client.read_exact(&mut ip)?;
                        std::net::Ipv6Addr::from(ip).to_string()
                    }
                    other => return Err(io::Error::other(format!("address type {other}"))),
                };
                let mut port = [0u8; 2];
                client.read_exact(&mut port)?;
                note(format!("socks {host}:{}", u16::from_be_bytes(port)));
                if request[1] != 1 {
                    return client.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]); // command not supported
                }
                client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
            }
        }
        let upstream = TcpStream::connect(("127.0.0.1", site))?;
        let (mut from_client, mut to_client) = (client.try_clone()?, client);
        let (mut to_site, mut from_site) = (upstream.try_clone()?, upstream);
        thread::spawn(move || {
            drop(io::copy(&mut from_client, &mut to_site));
            drop(to_site.shutdown(Shutdown::Write));
        });
        drop(io::copy(&mut from_site, &mut to_client));
        to_client.shutdown(Shutdown::Write)
    }

    /// What the checks share: the window's host, the local site, a folder for the stores' id files,
    /// and the ids of the stores made (removed again at the end).
    struct Lab<'a> {
        app: &'a App,
        site: &'a Site,
        dir: PathBuf,
        ids: RefCell<Vec<[u8; 16]>>,
    }

    impl Lab<'_> {
        /// A data store of its own, found by the id `App::load` would keep for a profile of this name.
        fn store(&self, name: &str) -> Result<[u8; 16], String> {
            let dir = self.dir.join(name);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let id = crate::store_id(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            self.ids.borrow_mut().push(id);
            Ok(id)
        }

        fn mock(&self, speaks: Speaks) -> Result<Mock, String> {
            Mock::start(speaks, self.site.port).map_err(|e| format!("mock proxy: {e}"))
        }

        /// A webview on the store `id`, built as `App::load` builds a profile's, after its proxy is set.
        fn open_url(&self, id: &[u8; 16], proxy: &Proxy, url: &str) -> Result<WebView, String> {
            turn(|| apply(id, proxy))?;
            let builder = WebViewBuilder::new()
                .with_url(url)
                .with_visible(false)
                .with_bounds(self.app.host.rects(false).1)
                .with_data_store_identifier(*id);
            turn(|| self.app.host.attach(builder)).map_err(|e| e.to_string())
        }

        /// The page `tag` on the made-up host: it only loads through a proxy that maps it to the site.
        fn open(&self, id: &[u8; 16], proxy: &Proxy, tag: &str) -> Result<WebView, String> {
            self.open_url(id, proxy, &format!("http://{HOST}/proxied-page-{tag}"))
        }

        /// Times the local site was asked for the page `tag`.
        fn hits(&self, tag: &str) -> usize {
            hits(self.site, tag)
        }

        fn wait_for(&self, what: &str, mocks: &[&Mock], done: impl Fn() -> bool) -> Result<(), String> {
            wait_for(self.site, what, mocks, done)
        }

        /// The profile goes to sleep: its webview is dropped and WebKit gets a moment to let go.
        fn sleep(view: WebView) {
            turn(|| drop(view));
            settle(300);
        }

        /// Ask WebKit to remove every store made, then the id files. Best effort.
        fn clean_up(&self) {
            remove_stores(&self.ids.borrow());
            drop(std::fs::remove_dir_all(&self.dir));
        }
    }

    /// Times the local site was asked for the page `tag`.
    fn hits(site: &Site, tag: &str) -> usize {
        let path = format!("/proxied-page-{tag}");
        site.seen().iter().filter(|p| **p == path).count()
    }

    /// Run the main loop until `done` holds; fail after 15 s, saying what the site and proxies saw.
    fn wait_for(site: &Site, what: &str, mocks: &[&Mock], done: impl Fn() -> bool) -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(15);
        while !done() {
            if Instant::now() >= end {
                let seen: Vec<_> = site.seen().into_iter().filter(|p| p.starts_with("/proxied")).collect();
                let proxies: Vec<_> = mocks.iter().map(|m| m.seen()).collect();
                return Err(format!("timed out waiting for {what}; the site saw {seen:?}, the proxies {proxies:?}"));
            }
            pump();
        }
        Ok(())
    }

    /// Ask WebKit to remove these data stores, for up to 5 s (it refuses one a webview still holds).
    fn remove_stores(ids: &[[u8; 16]]) {
        let left = Arc::new(Mutex::new(ids.to_vec()));
        let end = Instant::now() + Duration::from_secs(5);
        while !left.lock().unwrap().is_empty() && Instant::now() < end {
            let todo = left.lock().unwrap().clone(); // unlocked before asking: an answer may come straight back
            for id in todo {
                let left = left.clone();
                WebView::remove_data_store(&id, move |done| {
                    if done.is_ok() {
                        left.lock().unwrap().retain(|i| *i != id);
                    }
                });
            }
            settle(300);
        }
        let stuck = left.lock().unwrap().len();
        if stuck > 0 {
            eprintln!("note: {stuck} data store(s) of the proxy checks could not be removed");
        }
    }

    fn on(kind: Kind, mock: &Mock, login: Option<(&str, &str)>) -> Proxy {
        let (user, pass) = login.map_or_else(Default::default, |(u, p)| (u.to_string(), p.to_string()));
        Proxy { kind, host: "127.0.0.1".into(), port: mock.port, user, pass }
    }

    /// How many proxies WebKit says the data store `id` holds.
    fn proxies_on(id: &[u8; 16]) -> Result<usize, String> {
        // In a pool of its own: WebKit hands the store out autoreleased, and one still held when
        // the run ends cannot be removed (see `Lab::clean_up`).
        autoreleasepool(|_| {
            // SAFETY: `proxyConfigurations` is a plain getter returning an NSArray.
            let list: Retained<NSArray<NSObject>> = unsafe { msg_send![&*store_for(id)?, proxyConfigurations] };
            Ok(list.len())
        })
    }

    fn store_for(id: &[u8; 16]) -> Result<Retained<WKWebsiteDataStore>, String> {
        let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
        // SAFETY: on the main thread, with a non-zero id (the ids come from `store_id`).
        Ok(unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(*id), mtm) })
    }

    /// Whether `view` is built on the very store object WebKit hands out for `id`: the one `apply` set.
    fn is_on_store(view: &WebView, id: &[u8; 16]) -> Result<bool, String> {
        autoreleasepool(|_| {
            let webview = view.webview();
            // SAFETY: both are plain getters on the live webview and its configuration.
            let configuration: Retained<AnyObject> = unsafe { msg_send![&*webview, configuration] };
            // SAFETY: as above.
            let store: Retained<AnyObject> = unsafe { msg_send![&*configuration, websiteDataStore] };
            Ok(std::ptr::eq(Retained::as_ptr(&store).cast::<u8>(), Retained::as_ptr(&store_for(id)?).cast::<u8>()))
        })
    }

    /// Needs the main thread and a window; prints `ok  <check>` for each pass. The webviews are
    /// built on stores of their own, so nothing here touches the profiles the other checks use.
    pub fn checks(app: &mut App, site: &Site) -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("wisp-selftest-proxy-{}", std::process::id()));
        let lab = Lab { app, site, dir, ids: RefCell::default() };
        let result = run(&lab);
        lab.clean_up();
        drop(lab);
        result?;
        end_to_end(app, site)
    }

    fn run(lab: &Lab) -> Result<(), String> {
        const LOGIN: (&str, &str) = ("wisp-user", "wisp-pass");
        let target = format!("connect {HOST}:80");
        let socks_target = format!("socks {HOST}:80");

        // One proxied profile stays awake through the next check, to see that it stays alone.
        let http = lab.mock(Speaks::Http(None))?;
        let (proxied, plain) = (lab.store("http")?, lab.store("direct")?);
        let proxied_view = lab.open(&proxied, &on(Kind::Http, &http, None), "http")?;
        check("http proxy: a plain-http page goes through it as CONNECT", || {
            lab.wait_for("the page through the proxy", &[&http], || lab.hits("http") >= 1)?;
            ensure(http.count(&target) >= 1, || format!("the proxy saw {:?}, no {target}", http.seen()))?;
            same("requests that were not CONNECT", http.count("other"), 0)?;
            ensure(is_on_store(&proxied_view, &proxied)?, || "the webview is not on the store that got the proxy".into())?;
            same("proxies on that store", proxies_on(&proxied)?, 1)
        })?;
        check("a profile without a proxy never touches another's", || {
            let before = http.seen();
            let url = format!("http://127.0.0.1:{}/proxied-page-direct", lab.site.port);
            let view = lab.open_url(&plain, &Proxy::default(), &url)?;
            lab.wait_for("the direct page", &[&http], || lab.hits("direct") >= 1)?;
            settle(300);
            same("what the first profile's proxy saw", http.seen(), before)?;
            same("proxies on the plain profile's store", proxies_on(&plain)?, 0)?;
            same("proxies on the proxied profile's store", proxies_on(&proxied)?, 1)?;
            Lab::sleep(view);
            Ok(())
        })?;
        Lab::sleep(proxied_view);

        let socks = lab.mock(Speaks::Socks5(None))?;
        check("socks5 proxy without a login", || {
            let view = lab.open(&lab.store("socks")?, &on(Kind::Socks5, &socks, None), "socks")?;
            lab.wait_for("the page through the proxy", &[&socks], || lab.hits("socks") >= 1)?;
            ensure(socks.count(&socks_target) >= 1, || format!("the proxy saw {:?}, no {socks_target}", socks.seen()))?;
            Lab::sleep(view);
            Ok(())
        })?;
        let socks_login = lab.mock(Speaks::Socks5(Some(LOGIN)))?;
        check("socks5 proxy with a login", || {
            let view = lab.open(&lab.store("socks-login")?, &on(Kind::Socks5, &socks_login, Some(LOGIN)), "socks-login")?;
            lab.wait_for("the page through the proxy", &[&socks_login], || lab.hits("socks-login") >= 1)?;
            ensure(socks_login.count("login ok wisp-user") >= 1, || format!("the proxy saw {:?}", socks_login.seen()))?;
            ensure(socks_login.count(&socks_target) >= 1, || format!("the proxy saw {:?}", socks_login.seen()))?;
            Lab::sleep(view);
            Ok(())
        })?;
        let socks_refusing = lab.mock(Speaks::Socks5(Some(LOGIN)))?;
        check("socks5 proxy with a wrong login: refused, and the page never loads", || {
            let wrong = on(Kind::Socks5, &socks_refusing, Some((LOGIN.0, "not-the-password")));
            let view = lab.open(&lab.store("socks-wrong")?, &wrong, "socks-wrong")?;
            lab.wait_for("the proxy to refuse the login", &[&socks_refusing], || socks_refusing.count("login refused") >= 1)?;
            settle(1000);
            same("times the site was reached", lab.hits("socks-wrong"), 0)?;
            same("connections the proxy tunnelled", socks_refusing.count("socks "), 0)?;
            Lab::sleep(view);
            Ok(())
        })?;
        let http_login = lab.mock(Speaks::Http(Some(LOGIN)))?;
        check("http proxy with a login: the right one loads, a wrong one does not", || {
            let view = lab.open(&lab.store("http-login")?, &on(Kind::Http, &http_login, Some(LOGIN)), "http-login")?;
            lab.wait_for("the page through the proxy", &[&http_login], || lab.hits("http-login") >= 1)?;
            Lab::sleep(view);
            let before = http_login.count("connect");
            let wrong = on(Kind::Http, &http_login, Some((LOGIN.0, "not-the-password")));
            let view = lab.open(&lab.store("http-wrong")?, &wrong, "http-wrong")?;
            lab.wait_for("the proxy to turn the wrong login down", &[&http_login], || http_login.count("407 wrong login") >= 1)?;
            settle(1000);
            same("times the site was reached", lab.hits("http-wrong"), 0)?;
            same("tunnels opened for the wrong login", http_login.count("connect") - before, 0)?;
            Lab::sleep(view);
            Ok(())
        })?;
        check("a changed proxy takes effect when the profile sleeps and wakes", || {
            let (first, second) = (lab.mock(Speaks::Http(None))?, lab.mock(Speaks::Socks5(None))?);
            let id = lab.store("changing")?;
            let view = lab.open(&id, &on(Kind::Http, &first, None), "before")?;
            lab.wait_for("the page through the first proxy", &[&first], || lab.hits("before") >= 1)?;
            Lab::sleep(view);
            let tunnels = first.seen();
            // Woken with another proxy: the first sees nothing more, the second gets the page.
            let view = lab.open(&id, &on(Kind::Socks5, &second, None), "after")?;
            lab.wait_for("the page through the second proxy", &[&first, &second], || lab.hits("after") >= 1)?;
            ensure(second.count(&socks_target) >= 1, || format!("the second proxy saw {:?}", second.seen()))?;
            same("what the first proxy saw", first.seen(), tunnels)?;
            Lab::sleep(view);
            // Woken with none: the store holds no proxy at all (it keeps the last one until told otherwise).
            let view = lab.open_url(&id, &Proxy::default(), &format!("http://127.0.0.1:{}/proxied-page-none", lab.site.port))?;
            lab.wait_for("the page without a proxy", &[&first, &second], || lab.hits("none") >= 1)?;
            same("proxies on the store", proxies_on(&id)?, 0)?;
            Lab::sleep(view);
            Ok(())
        })
    }

    /// The sidebar's own commands (`newprofile`, `netset`, `del`), sent as its dialog sends them,
    /// against the mock proxies. The profiles are real ones, named `px-...`, and are all deleted
    /// again, pass or fail: `del` takes the Keychain item of a profile with it, and the data
    /// stores are removed here.
    fn end_to_end(app: &mut App, site: &Site) -> Result<(), String> {
        let mut ids = Vec::new();
        let kept = std::mem::replace(&mut app.keeps_store, true);
        let result = commands(app, site, &mut ids);
        app.keeps_store = kept;
        for name in app.names().into_iter().filter(|n| n.starts_with("px-")) {
            drop(ui(app, &format!("del:{name}")));
        }
        settle(300);
        remove_stores(&ids);
        result
    }

    /// The id of the data store in a profile folder, kept in `ids` to remove the store later.
    fn remember(ids: &mut Vec<[u8; 16]>, dir: &Path) -> Result<[u8; 16], String> {
        let bytes = fs::read(dir.join("store_id")).map_err(|e| format!("{}/store_id: {e}", dir.display()))?;
        let id = <[u8; 16]>::try_from(bytes).map_err(|_| format!("{}/store_id is not 16 bytes", dir.display()))?;
        ids.push(id);
        Ok(id)
    }

    /// Load the page `tag` (on the made-up host) in the profile that is showing, and wait until the
    /// local site is asked for it, which only a proxy that maps the host to the site can make happen.
    fn go(app: &mut App, site: &Site, mocks: &[&Mock], tag: &str) -> Result<(), String> {
        let before = hits(site, tag);
        ui(app, &format!("go:http://{HOST}/proxied-page-{tag}"))?;
        wait_for(site, &format!("the page {tag} through the proxy"), mocks, || hits(site, tag) > before)
    }

    fn read(path: &Path) -> Result<String, String> {
        fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Files under `dir` (up to 4 MiB each) that contain `needle`.
    fn files_holding(dir: &Path, needle: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(files_holding(&path, needle));
            } else if let Ok(bytes) = fs::read(&path)
                && bytes.len() <= 4 << 20
                && bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
            {
                found.push(path);
            }
        }
        found
    }

    fn commands(app: &mut App, site: &Site, ids: &mut Vec<[u8; 16]>) -> Result<(), String> {
        const USER: &str = "wisp-user";
        const SECRET: &str = "e2e-test-secret-7"; // a test value, not a real password
        let root = app.root.clone();
        let dir = |name: &str| root.join(name);
        let reached = format!("{HOST}:80");
        let live = |app: &App| app.live.keys().cloned().collect::<Vec<_>>().join(",");
        let mock = |speaks| Mock::start(speaks, site.port).map_err(|e| format!("setup: mock proxy: {e}"));
        let (mut http_id, mut socks_id) = ([0u8; 16], [0u8; 16]);

        let http = mock(Speaks::Http(None))?;
        check("newprofile with an http proxy saves it without a password, opens the profile, and its page goes through", || {
            ui(app, &format!("newprofile:px-http\thttp\t127.0.0.1\t{}\t\t", http.port))?;
            http_id = remember(ids, &dir("px-http"))?;
            let saved = read(&dir("px-http").join("network"))?;
            for line in ["kind=http".to_string(), "host=127.0.0.1".into(), format!("port={}", http.port), "user=".into()] {
                ensure(saved.lines().any(|l| l == line), || format!("the network file has no line {line:?}: {saved:?}"))?;
            }
            ensure(!saved.to_lowercase().contains("pass"), || format!("the network file mentions a password: {saved:?}"))?;
            same("awake profiles", live(app), "px-http")?;
            same("showing", app.active.as_deref(), Some("px-http"))?;
            go(app, site, &[&http], "e2e-http")?;
            let target = format!("connect {reached}");
            ensure(http.count(&target) >= 1, || format!("the proxy saw {:?}, no {target}", http.seen()))?;
            same("requests that were not CONNECT", http.count("other"), 0)?;
            same("proxies on the profile's store", proxies_on(&http_id)?, 1)
        })?;

        let socks = mock(Speaks::Socks5(Some((USER, SECRET))))?;
        check("newprofile with a login keeps the password out of the file, in the Keychain, and logs in with it", || {
            ui(app, &format!("newprofile:px-socks\tsocks5\t127.0.0.1\t{}\t{USER}\t{SECRET}", socks.port))?;
            let d = dir("px-socks");
            socks_id = remember(ids, &d)?;
            let saved = read(&d.join("network"))?;
            ensure(saved.lines().any(|l| l == format!("user={USER}")), || format!("the network file has no user line: {saved:?}"))?;
            let holders = files_holding(&d, SECRET);
            ensure(holders.is_empty(), || format!("the password is in the profile folder, in {holders:?}"))?;
            ensure(network::has_secret(&d), || "no password is stored for the profile".into())?;
            ensure(network::load(&d).pass == SECRET, || "network::load does not return the password that was saved".into())?;
            go(app, site, &[&socks], "e2e-socks")?;
            ensure(socks.count(&format!("login ok {USER}")) >= 1, || format!("the proxy saw {:?}", socks.seen()))?;
            ensure(socks.count(&format!("socks {reached}")) >= 1, || format!("the proxy saw {:?}", socks.seen()))?;
            same("proxies on the profile's store", proxies_on(&socks_id)?, 1)
        })?;

        check("netset none puts the profile to sleep, and its next page does not touch the old proxy", || {
            ui(app, "open:px-http")?;
            settle(1000); // a page still on its way would be counted below
            let (before, loads) = (http.seen(), hits(site, "e2e-http"));
            ui(app, "netset:px-http\tnone\t\t\t\t")?;
            ensure(!dir("px-http").join("network").exists(), || "the network file is still there".into())?;
            same("showing", app.active.as_deref(), Some("px-http"))?;
            ensure(app.live.contains_key("px-http"), || "the profile did not wake again".into())?;
            // Woken, it goes back to its last page. That host exists only inside the mock proxies,
            // so with the proxy gone the page cannot load: neither the proxy nor the site is asked.
            settle(2500);
            same("what the old proxy saw", http.seen(), before)?;
            same("times the site was asked for the page", hits(site, "e2e-http"), loads)?;
            // Still one: a store that went through wisp's relay stays on it, which now goes straight out.
            same("proxies on the profile's store", proxies_on(&http_id)?, 1)
        })?;

        let socks2 = mock(Speaks::Socks5(Some((USER, SECRET))))?;
        check("netset with the keep-password mark keeps the stored password, and the new proxy gets the login", || {
            ui(app, "open:px-socks")?;
            let (d, old) = (dir("px-socks"), socks.seen());
            // The old WebKit session may still hold an authenticated connection.
            // Use the same store migration as a proxy change in the app.
            app.keeps_store = false;
            ui(app, &format!("netset:px-socks\tsocks5\t127.0.0.1\t{}\t{USER}\t\u{1}", socks2.port))?;
            let deadline = Instant::now() + Duration::from_secs(90);
            while app.sharing.busy() && Instant::now() < deadline {
                if app.sharing.due().is_some_and(|at| at <= Instant::now()) {
                    // No tao events are delivered in a self-test. Advance the storage
                    // job when a site times out, then check the live page on the new store.
                    let _ = turn(|| app.share_step());
                }
                pump();
            }
            app.keeps_store = true;
            ensure(!app.sharing.busy(), || "the proxy change did not finish".into())?;
            let new_store = remember(ids, &d)?;
            ensure(new_store != socks_id, || "the profile kept the old network session".into())?;
            let saved = read(&d.join("network"))?;
            ensure(saved.lines().any(|l| l == format!("port={}", socks2.port)), || format!("the network file is {saved:?}"))?;
            ensure(!saved.contains(SECRET) && !saved.contains('\u{1}'), || "the network file holds the password or the mark".into())?;
            ensure(network::load(&d).pass == SECRET, || "the stored password was lost or changed".into())?;
            wait_for(site, "the profile to reload through the new proxy", &[&socks2], || {
                socks2.count(&format!("login ok {USER}")) >= 1 && socks2.count(&format!("socks {reached}")) >= 1
            })?;
            settle(300);
            same("what the old proxy saw", socks.seen(), old)?;
            same("proxies on the profile's store", proxies_on(&new_store)?, 1)
        })?;

        check("netset none also removes the stored password", || {
            ui(app, &format!("newprofile:px-gone\tsocks5\t127.0.0.1\t{}\t{USER}\t{SECRET}", socks2.port))?;
            let d = dir("px-gone");
            remember(ids, &d)?;
            ensure(network::has_secret(&d), || "no password was stored to remove".into())?;
            // A page of the mock's host first: woken without a proxy the profile returns to its
            // last page, which cannot load there, instead of going to the real home page.
            go(app, site, &[&socks2], "e2e-gone")?;
            ui(app, "netset:px-gone\tnone\t\t\t\t")?;
            ensure(!network::has_secret(&d), || "the password is still stored".into())?;
            ensure(!d.join("network").exists(), || "the network file is still there".into())?;
            same("proxy of the profile", network::load(&d), Proxy::default())
        })?;

        check("newprofile that is refused leaves nothing behind, and the sidebar shows why", || {
            let listing = || {
                let mut names: Vec<_> = fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.file_name()).collect();
                names.sort();
                names
            };
            let (before, awake) = (listing(), live(app));
            let port = socks2.port;
            let refused = [
                ("port too large", "newprofile:px-bad\thttp\t127.0.0.1\t99999\t\t".to_string(), "port"),
                ("port zero", "newprofile:px-bad\thttp\t127.0.0.1\t0\t\t".to_string(), "port"),
                ("no host", "newprofile:px-bad\thttp\t\t8080\t\t".to_string(), "host"),
                ("host with a path", format!("newprofile:px-bad\tsocks5\tproxy.example/x\t{port}\t{USER}\t{SECRET}"), "host name"),
                ("unknown kind", format!("newprofile:px-bad\tftp\t127.0.0.1\t{port}\t\t"), "Choose"),
                ("no name", format!("newprofile:\thttp\t127.0.0.1\t{port}\t\t"), "name"),
                ("bad name", format!("newprofile:px bad!\thttp\t127.0.0.1\t{port}\t\t"), "Names"),
                // The name is taken: the profile that has it keeps its proxy and its password.
                ("name taken", format!("newprofile:px-socks\thttp\t127.0.0.1\t{port}\tother\tother-secret"), "already exists"),
            ];
            for (what, msg, expect) in refused {
                let err = turn(|| app.on_ui(&msg)).err().ok_or_else(|| format!("{what}: was not refused"))?.to_string();
                ensure(err.contains(expect), || format!("{what}: the error is {err:?}, expected it to mention {expect:?}"))?;
                turn(|| app.sync(&err)); // what the event loop does with a refusal: the sidebar's fail()
                // The answer is JSON, which writes a slash as `\/`.
                let shown = ask(&app.ui, "document.getElementById('err').textContent")?.replace("\\/", "/");
                ensure(shown.contains(&err), || format!("{what}: the sidebar shows {shown}, not {err:?}"))?;
                ensure(listing() == before, || format!("{what}: the profile folder changed: {:?}", listing()))?;
                same(&format!("{what}: awake profiles"), live(app), awake.as_str())?;
            }
            turn(|| app.sync(""));
            let d = dir("px-socks");
            same("the existing profile's port", network::settings(&d).port, socks2.port)?;
            ensure(network::load(&d).pass == SECRET, || "the existing profile lost its password".into())
        })?;

        check("del removes the folder and the stored password", || {
            let d = dir("px-socks");
            let id = fs::read(d.join("store_id")).map_err(|e| e.to_string())?;
            ensure(network::has_secret(&d), || "no password was stored, so this would prove nothing".into())?;
            settle(300); // a real click comes turns later, once WebKit has let go of the old webview
            ui(app, "del:px-socks")?;
            ensure(!d.exists(), || "the profile folder is still there".into())?;
            // The same store id in a fresh folder: the Keychain has nothing under it any more.
            fs::create_dir_all(&d).map_err(|e| e.to_string())?;
            fs::write(d.join("store_id"), id).map_err(|e| e.to_string())?;
            let (stored, loaded) = (network::has_secret(&d), network::load(&d));
            drop(fs::remove_dir_all(&d));
            ensure(!stored, || "the password is still in the Keychain".into())?;
            ensure(loaded.pass.is_empty(), || "network::load still returns a password".into())
        })
    }
}
