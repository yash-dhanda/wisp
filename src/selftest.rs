//! `wisp --selftest`: end-to-end checks on real webviews in a real window, against a local site.
//! Covers the live pool, address restore, per-profile cookies (isolated and persistent), ad
//! blocking, rename and delete.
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

/// Run every check in a throwaway profile folder under the temp dir, printing `ok  <check>` for
/// each one that passes. Stops at the first failure and returns it as "<check>: <why>". The
/// window and the folder are gone when this returns, pass or fail.
pub fn run() -> Result<(), String> {
    // Before App::new compiles the block list: puts localhost on it, so the ad-block check has a
    // blocked host the local site can serve.
    crate::rules::SELFTEST.store(true, Ordering::Relaxed);
    let site = Site::start().map_err(|e| format!("setup: local site: {e}"))?;
    let root = std::env::temp_dir().join(format!("wisp-selftest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let event_loop = event_loop();
    let window = WindowBuilder::new()
        .with_title("wisp selftest")
        .build(&event_loop)
        .map_err(|e| format!("setup: window: {e}"))?;
    let result = match App::new(Host::new(window), event_loop.create_proxy(), root.clone()) {
        Ok(mut app) => {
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
    };
    let _ = fs::remove_dir_all(&root);
    result
}

/// Every check, in order. Same assertions as the window test this replaced.
fn checks(app: &mut App, site: &Site, root: &Path) -> Result<(), String> {
    let live = |app: &App| app.live.keys().cloned().collect::<Vec<_>>().join(",");
    settle(800); // let WebKit compile the block list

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
        let page = app.active_view().ok_or("no page is showing")?;
        ask(page, "(()=>{window.open('/page-popup');return 1})()")?;
        wait(site, "window.open to load in this profile", || site.count("/page-popup") >= 1)?;
        same("still one page per profile", live(app), "a,c")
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

    /// Answer on a thread of its own until the process ends.
    fn serve(&self, listener: TcpListener) {
        let (seen, port) = (self.seen.clone(), self.port);
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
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
                } else {
                    String::new()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                seen.lock().unwrap().push(path);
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
