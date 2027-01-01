//! `wisp --apptest`: the real app in its real event loop, driven through its own sidebar buttons,
//! against a site, a share server and proxies on this PC. Covers what `--selftest` cannot (its
//! loop is not tao's): sharing a profile and adding it, cancelling a link, importing cookies, and
//! on Windows the relay every proxied profile uses. Needs no internet. Prints `ok  <check>` per check.

use crate::{App, Host, Msg, network::Kind, relay_test as relay};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant},
};
use tao::{
    event::Event,
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopWindowTarget},
    platform::run_return::EventLoopExtRunReturn,
    window::WindowBuilder,
};

#[path = "apptest/stress.rs"]
pub mod stress;
#[path = "apptest/screens.rs"]
mod screens;
#[path = "apptest/upgrade.rs"]
mod upgrade;
#[path = "apptest/library.rs"]
mod library;
#[cfg(target_os = "macos")]
#[path = "apptest/outside.rs"]
mod outside;
#[cfg(target_os = "macos")]
#[path = "apptest/asks.rs"]
mod asks;
#[path = "apptest/scripts.rs"]
mod scripts;
#[cfg(windows)]
#[path = "apptest/pages.rs"]
mod pages;
#[path = "apptest/parity.rs"]
mod parity;
#[path = "apptest/press.rs"]
mod press;
#[cfg(target_os = "macos")]
#[path = "apptest/console.rs"]
mod console;
#[cfg(target_os = "macos")]
#[path = "apptest/downloads.rs"]
mod downloads;
#[cfg(target_os = "macos")]
#[path = "apptest/identity.rs"]
mod identity;

const LIMIT: Duration = Duration::from_secs(12);
/// Pieces the site has sent of its files that never end.
static DRIPPED: AtomicUsize = AtomicUsize::new(0);
/// A host that exists nowhere: only a proxy that maps it to the local site can load it.
const FAR: &str = "wisp-app-test.invalid";

struct Lab {
    el: EventLoop<Msg>,
    app: App,
    site: Site,
    /// Questions put to the sidebar, so each has a number of its own.
    asked: u64,
    /// The user's other device: it runs along, and gets what is meant for it.
    other: Option<App>,
}

type Check = Result<(), String>;

/// `only`: "second-lock" only counts UDP, with the WebRTC switches left out, so that the second lock
/// stands alone; "proxy-change" is a proxy set on a used profile; "accounts" does only that part, "upgrade" the profiles of before accounts, "library" the bookmarks, "screens" the account screens when things go wrong, and "iphone" the one with wisp on an iPhone (ios/mactest.sh).
pub fn run(only: &str) -> Check {
    #[cfg(windows)]
    crate::winproxy::NO_WEBRTC_SWITCH.store(only == "second-lock", std::sync::atomic::Ordering::Relaxed);
    let site = Site::start().map_err(|e| format!("setup: {e}"))?;
    let root = std::env::temp_dir().join(format!("wisp-apptest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    crate::stores::track();
    let el = EventLoopBuilder::<Msg>::with_user_event().build();
    #[cfg(target_os = "macos")]
    crate::mac::quit::install(el.create_proxy());
    let window = WindowBuilder::new().with_title("wisp app test").build(&el).map_err(|e| e.to_string())?;
    let mut app = App::new(Host::new(window), el.create_proxy(), root.clone()).map_err(|e| e.to_string())?;
    app.account.free = true;
    app.sharing.server = Some(format!("{}/api/share", site.base()));
    let mut lab = Lab { el, app, site, asked: 1, other: None };
    let result = match only {
        "second-lock" => lab.second_lock(),
        "proxies" => lab.proxies(),
        "proxy-change" => lab.proxy_change(),
        "accounts" | "iphone" => lab.accounts(only == "iphone"),
        "stress" => lab.stress(),
        "upgrade" => lab.upgrade(),
        "screens" => lab.screens(),
        "library" => lab.bookmarks(),
        "scripts" => lab.scripts(),
        "press" => lab.press(),
        "parity" => lab.parity(),
        #[cfg(target_os = "macos")]
        "console" => lab.console(),
        #[cfg(windows)]
        "pages" => lab.pages(),
        "share-route" => lab.share_route(),
        #[cfg(target_os = "macos")]
        "downloads" => lab.downloads(),
        #[cfg(target_os = "macos")]
        "asks" => lab.asks(),
        #[cfg(target_os = "macos")]
        "outside" => lab.outside(),
        #[cfg(target_os = "macos")]
        "identity" => lab.identity(),
        _ => lab.checks().and_then(|()| lab.bookmarks()).and_then(|()| lab.files()).and_then(|()| lab.scripts()).and_then(|()| lab.press()).and_then(|()| lab.parity()).and_then(|()| lab.accounts(false)).and_then(|()| lab.upgrade()).and_then(|()| lab.screens()),
    };
    if result.is_err() {
        eprintln!("site: {:#?}", lab.site.seen());
        for (name, p) in &lab.app.live {
            eprintln!("{name}: at {:?}, loading {}", p.view.url().ok(), p.loading.is_some());
        }
        eprintln!("sidebar: {:?}", lab.js("return $('xdlg').innerText+' | '+$('err').textContent"));
    }
    for name in lab.app.names() {
        let _ = lab.say(&format!("del:{name}"));
    }
    lab.idle(500);
    // macOS: the data stores of every profile the checks made, once no webview holds them.
    lab.app.live.clear();
    let mut removal = crate::stores::Removal::new();
    let _ = lab.within(Duration::from_secs(30), "this run's data stores to go", |_, _| removal.done().then_some(()));
    drop(lab);
    // On Windows the browser holds its files a little longer than its last view.
    for _ in 0..40 {
        if fs::remove_dir_all(&root).is_ok() || !root.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(250));
    }
    result
}

impl Lab {
    /// Run the app until `done` gives something. Everything that opens a web view or waits for one
    /// happens in here, as in the real app: outside its event loop tao has nobody to give events to.
    /// Downloads, where wisp takes care of them itself, and what the system sends by itself.
    fn files(&mut self) -> Check {
        #[cfg(target_os = "macos")]
        self.downloads().and_then(|()| self.outside()).and_then(|()| self.asks())?;
        #[cfg(windows)]
        self.pages()?;
        Ok(())
    }

    fn until<T>(&mut self, what: &str, done: impl FnMut(&mut App, &Site) -> Option<T>) -> Result<T, String> {
        self.within(LIMIT, what, done)
    }

    fn within<T>(&mut self, limit: Duration, what: &str, mut done: impl FnMut(&mut App, &Site) -> Option<T>) -> Result<T, String> {
        self.within_at(limit, what, |app, site, _| done(app, site))
    }

    /// `within`, with what a new window is built on.
    fn within_at<T>(&mut self, limit: Duration, what: &str, mut done: impl FnMut(&mut App, &Site, &EventLoopWindowTarget<Msg>) -> Option<T>) -> Result<T, String> {
        let (app, other, site, end) = (&mut self.app, &mut self.other, &self.site, Instant::now() + limit);
        let mut out = None;
        // macOS can return early, from the stop that ended the run before.
        while out.is_none() && Instant::now() < end {
            self.el.run_return(|event, target, flow| {
                let working = crate::may_work(&event);
                if let Event::UserEvent(msg) = event {
                    let theirs = match &msg {
                        Msg::Account(turn, _) => other.as_ref().is_some_and(|o| o.account.turn == *turn),
                        Msg::PorterAt(id, _) | Msg::PorterSaid(id, _) => other.as_ref().is_some_and(|o| o.sharing.at_work(*id)),
                        #[cfg(target_os = "macos")]
                        Msg::PorterSites(id, _) => other.as_ref().is_some_and(|o| o.sharing.at_work(*id)),
                        _ => false,
                    };
                    match other {
                        Some(other) if theirs => other.handle(msg),
                        _ => app.handle(msg),
                    }
                }
                if working && out.is_none() {
                    if let Some(other) = other {
                        other.tick();
                    }
                    app.tick();
                    out = done(app, site, target);
                }
                *flow = ControlFlow::WaitUntil(app.next_tick().min(Instant::now() + Duration::from_millis(20)));
                if out.is_some() || Instant::now() >= end {
                    *flow = ControlFlow::Exit;
                }
            });
        }
        out.ok_or_else(|| format!("timed out waiting for {what}"))
    }

    /// Do something with the app, inside its loop.
    fn act<T>(&mut self, act: impl FnOnce(&mut App) -> T) -> Result<T, String> {
        let mut act = Some(act);
        self.until("the app's turn", |app, _| act.take().map(|act| act(app)))
    }

    /// What a click in the sidebar would send.
    fn say(&mut self, word: &str) -> Check {
        self.act(|app| app.on_ui(word).map(drop).map_err(|e| e.to_string()))??;
        // A new proxy can take the profile's logins to a new store first (Windows, macOS).
        match word.strip_prefix("netset:").and_then(|rest| rest.split_once('\t')) {
            Some((name, _)) => self.until("the profile's logins to be moved", |app, _| (!app.sharing.moving(name)).then_some(())),
            None => Ok(()),
        }
    }

    fn idle(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        let _ = self.until("nothing", |_, _| (Instant::now() >= end).then_some(()));
    }

    /// Run `code` in the sidebar and return its result as text.
    fn js(&mut self, code: &str) -> Result<String, String> {
        let slot = Arc::new(Mutex::new(None));
        // Asked again now and then until answered: a question put before the page is up is lost.
        // The page runs each question once.
        let id = self.asked;
        self.asked += 1;
        let code = format!("String((()=>{{window.__q=window.__q||{{}};if(!('{id}' in __q))__q['{id}']=String((()=>{{{code}}})());return __q['{id}']}})())");
        let end = Instant::now() + LIMIT;
        while Instant::now() < end {
            let put = slot.clone();
            self.app.ui.evaluate_script_with_callback(&code, move |raw| *put.lock().unwrap() = Some(raw)).map_err(|e| e.to_string())?;
            let again = Instant::now() + Duration::from_millis(900);
            let got = self.until("the sidebar's answer", |_, _| slot.lock().unwrap().take().map(Some).or((Instant::now() >= again).then_some(None)))?;
            if let Some(raw) = got.filter(|raw| !raw.is_empty()) {
                return Ok(crate::json::parse(&raw).and_then(|v| v.str().map(str::to_string)).unwrap_or(raw));
            }
        }
        Err("the sidebar does not answer".to_string())
    }

    /// Click through the sidebar: `code` is statements, with no result.
    fn click(&mut self, code: &str) -> Check {
        self.js(&format!("{code};return 'done'")).map(drop)
    }

    /// Wait until the sidebar's `code` (an expression) is `want`.
    fn shows(&mut self, code: &str, want: &str) -> Check {
        let end = Instant::now() + LIMIT;
        loop {
            let got = self.js(&format!("return {code}"))?;
            if got == want {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err(format!("{code} is {got:?}, expected {want:?}"));
            }
            self.idle(60);
        }
    }

    fn holds(&mut self, code: &str) -> Check {
        self.shows(&format!("({code}) ? 'yes' : 'no: ' + $(A.gate || A.open ? 'adlg' : 'xdlg').innerText"), "yes")
    }

    /// Wait until the page of `name` is up, so what it asks for is not taken for something later.
    fn settled(&mut self, name: &str) -> Check {
        self.until(&format!("the page of {name}"), |app, _| app.live.get(name).is_some_and(|p| p.loading.is_none()).then_some(()))?;
        self.idle(150);
        Ok(())
    }

    /// Wait for a request to the site that `path` and `cookies` fit.
    fn asked(&mut self, path: &str, cookies: &[&str], from: usize) -> Check {
        self.until(&format!("{path} with {cookies:?}"), |_, site| site.seen()[from..].iter().any(|(p, c)| p.starts_with(path) && cookies.iter().all(|x| c.contains(x))).then_some(()))
    }

    /// Open the page that sends UDP every way a page can, in `name`, and wait until it has begun.
    fn udp(&mut self, ear: &Ear, name: &str) -> Check {
        self.say(&format!("open:{name}"))?;
        let from = self.site.seen().len();
        // By 127.0.0.1, which a proxied profile also reaches through its proxy: only there is the page a secure one.
        self.say(&format!("go:{}/udp?{}", self.site.base(), ear.at))?;
        // On Windows both tries with WebRTC, page and frame, must really have been made.
        self.asked(if cfg!(windows) { "/udp-begun?sent%20%7C%20sent%20%7C%20" } else { "/udp-begun?" }, &[], from)
    }

    fn cookies(&mut self, name: &str) -> Vec<String> {
        let list = self.act(|app| app.live.get(name).and_then(|p| crate::sharing::cookies(&p.view).ok())).ok().flatten().unwrap_or_default();
        list.iter().map(|c| format!("{}={}@{}{}", c.name, c.value, c.domain, if c.host_only { "" } else { " and below" })).collect()
    }

    fn check(&mut self, name: &str, body: impl FnOnce(&mut Lab) -> Check) -> Check {
        body(self).map_err(|why| format!("{name}: {why}"))?;
        println!("ok  {name}");
        Ok(())
    }

    fn make_link(&mut self, name: &str) -> Result<String, String> {
        self.click(&format!("shareOpen('{name}'); $('x-trust').click(); $('x-make').click()"))?;
        self.shows("X.view", "link")?;
        self.js("return $('x-link').value")
    }

    /// Paste `link` as someone who got it would, and agree to open it.
    fn paste_link(&mut self, link: &str) -> Check {
        self.click(&format!("$('o-add').click(); $('x-paste').value='{link}'; $('x-paste-go').click()"))?;
        self.shows("X.view", "ask")?;
        self.click("$('x-take').click()")
    }

    fn share_route(&mut self) -> Check {
        self.check("a shared link opened from a proxied profile fails closed", |lab| {
            lab.shows("typeof shareOpen", "function")?;
            lab.say("newprofile:giver\tnone\t\t\t\t")?;
            let link = lab.make_link("giver")?;
            lab.click("shareClose()")?;
            lab.say("newprofile:locked\thttp\t127.0.0.1\t9\t\t")?;
            lab.say(&format!("go:{link}"))?;
            lab.shows("X.view", "ask")?;
            lab.click("$('x-take').click()")?;
            lab.holds("!$('x-err').hidden && $('x-err').textContent.length > 0")?;
            lab.shows("X.view", "ask")?;
            lab.click("shareClose()")
        })?;
        self.share_retry()
    }

    /// The server gives a link to the first claim token it sees, for good (site/worker/share.js), so every
    /// further try of this wisp must say the same one. Needs a profile `giver`.
    fn share_retry(&mut self) -> Check {
        self.check("a link whose answer got lost opens on the next try, and again after its preview was closed", |lab| {
            let link = lab.make_link("giver")?;
            lab.click("shareClose()")?;
            lab.site.limit.lose.store(1, SeqCst);
            lab.paste_link(&link)?;
            lab.holds("!$('x-err').hidden && $('x-err').textContent.length > 0")?;
            ensure(lab.site.limit.lose.load(SeqCst) == 0, "no answer was lost")?;
            lab.click("$('x-take').click()")?;
            lab.shows("X.view", "got")?;
            lab.holds("$('x-got-view').innerText.includes('link cannot be used again')")?;
            lab.click("shareClose()")?;
            // "Not now" and Escape while it is being opened leave it there.
            lab.click(&format!("$('o-add').click(); $('x-paste').value='{link}'; $('x-paste-go').click()"))?;
            lab.shows("X.view", "ask")?;
            lab.click("$('x-take').click(); $('x-ask-view').querySelector('[data-x=\"close\"]').click(); $('x-take').dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}))")?;
            lab.shows("X.view", "got")?;
            lab.click("shareClose()")
        })
    }

    fn checks(&mut self) -> Check {
        let page = format!("{}/in", self.site.base());
        self.app.floor_mb = 0; // whatever RAM this PC has free, nothing goes to sleep here
        self.shows("typeof shareOpen", "function")?;

        // A name just deleted or renamed away is watched, and what turns up under it is removed. A
        // profile the user then puts under that name is not that. None of these is ever on screen.
        self.check("a profile renamed to a name just freed stays", |lab| {
            let root = lab.app.root.clone();
            for (profile, holds) in [("work", "old"), ("tmp", "first"), ("tmp2", "second")] {
                fs::create_dir_all(root.join(profile)).and_then(|()| fs::write(root.join(profile).join("kept"), holds)).map_err(|e| e.to_string())?;
            }
            let kept = |n: &str| fs::read_to_string(root.join(n).join("kept")).unwrap_or_default();
            lab.say("del:work")?;
            lab.say("ren:tmp:work")?;
            ensure(lab.app.names() == ["tmp2", "work"] && kept("work") == "first", "after a delete, the renamed profile is gone")?;
            lab.say("ren:work:away")?;
            lab.say("ren:tmp2:work")?;
            ensure(lab.app.names() == ["away", "work"] && kept("work") == "second", "after a rename, the renamed profile is gone")?;
            // Only its letters' case: on this disk the new name is "there" already, and is the same folder.
            lab.say("ren:work:Work")?;
            ensure(lab.app.names() == ["Work", "away"] && kept("Work") == "second", &format!("another case gave {:?}", lab.app.names()))?;
            ensure(lab.say("ren:Work:AWAY").is_err() && lab.app.names() == ["Work", "away"], "a name another profile has in other letters was taken")?;
            lab.say("ren:Work:work")?;
            lab.say("del:work")?;
            // Made again at once with a proxy: the folder is the new profile's, and keeps it.
            lab.say("newprofile:work\thttp\t127.0.0.1\t9\t\t")?;
            ensure(lab.app.names() == ["away", "work"] && root.join("work").join("network").exists(), "a profile made under a name just deleted lost its proxy")?;
            lab.say("del:work")?;
            lab.say("del:away")?;
            ensure(lab.app.names().is_empty(), "the deleted profiles are back")
        })?;

        self.check("a page signs a profile in", |lab| {
            lab.act(|app| app.open("giver", Some(&page)).map(drop).map_err(|e| e.to_string()))??;
            lab.asked("/saw?store=none", &["sid=secret1", "seen=1"], 0)
        })?;
        let link = self.make_link("giver")?;
        self.check("the link holds the key and the server only sealed bytes", |lab| {
            let (id, key) = crate::share::parse_link(&link).ok_or(format!("not a link: {link}"))?;
            let sealed = lab.site.shares.lock().unwrap().get(&id).cloned().ok_or("the server has no such share")?;
            ensure(!sealed.windows(7).any(|w| w == b"secret1"), "the cookie is readable on the server")?;
            let p = crate::share::Shared::open(&sealed, &key)?;
            ensure(p.cookies.iter().any(|c| c.name == "sid" && c.value == "secret1" && c.http_only), "the HttpOnly login is missing")?;
            if cfg!(any(windows, target_os = "macos")) {
                ensure(p.storage.iter().any(|(_, kv)| kv.iter().any(|(k, v)| k == "k" && v == "kept")), "the site's saved data is missing")?;
            }
            lab.holds("$('x-facts').textContent.includes('2 cookies from 1 site')")
        })?;
        self.check("the receiver sees what is inside, and adding it signs in", |lab| {
            lab.click("shareClose()")?;
            lab.paste_link(&link)?;
            lab.shows("X.view", "got")?;
            lab.holds("$('x-got').innerText.includes('127.0.0.1') && $('x-got').innerText.includes('giver')")?;
            ensure(lab.app.names() == ["giver"], "added before the user said so")?;
            let id = crate::share::parse_link(&link).ok_or("missing link")?.0;
            ensure(lab.site.shares.lock().unwrap().contains_key(&id), "preview spent the link")?;

            let from = lab.site.seen().len();
            lab.click("$('x-accept').click()")?;
            lab.shows("X.view", "done")?;
            lab.asked("/in", &["sid=secret1", "seen=1"], from)?;
            lab.asked(if cfg!(any(windows, target_os = "macos")) { "/saw?store=kept" } else { "/saw?store=none" }, &["sid=secret1"], from)?;
            ensure(lab.app.active.as_deref() == Some("giver-2"), "the new profile is not on screen")?;
            let seed = |n: &str| fs::read(lab.app.root.join(n).join("fp_seed")).ok();
            ensure(seed("giver").is_some() && seed("giver") == seed("giver-2"), "it does not look like the same device")
        })?;
        self.check("a link opens once", |lab| {
            lab.click("shareClose()")?;
            lab.paste_link(&link)?;
            lab.holds("$('x-err').textContent.includes('gone')")?;
            lab.click("shareClose()")
        })?;
        self.share_retry()?;
        self.check("a cancelled link opens nothing", |lab| {
            let link = lab.make_link("giver")?;
            lab.click("$('x-revoke').click()")?;
            lab.shows("X.view", "done")?;
            lab.click("shareClose()")?;
            lab.paste_link(&link)?;
            lab.holds("$('x-err').textContent.includes('gone')")?;
            lab.click("shareClose()")
        })?;
        self.check("cookies are imported, awake and asleep", |lab| {
            let import = |text: &str| format!("shareOpen('giver-2'); $('x-to-cookies').click(); $('x-text').value={}; $('x-site').value='shop.example.com'; $('x-import').click()", crate::userscripts::js_string(text));
            lab.click(&import(r#"[{"domain":".example.com","name":"wide","value":"1","path":"/","secure":true,"expirationDate":1999999999},{"domain":"www.example.com","hostOnly":true,"name":"narrow","value":"2","path":"/","session":true}]"#))?;
            lab.shows("X.view + $('x-done').textContent", "doneAdded 2 cookies to giver-2.")?;
            lab.click("shareClose()")?;
            lab.say("close:giver-2")?;
            lab.click(&import("a=1; b=2"))?;
            lab.shows("X.view + $('x-done').textContent", "doneAdded 2 cookies to giver-2.")?;
            lab.click("shareClose(); post('open:giver-2')")?;
            lab.until("the profile to wake", |app, _| app.live.contains_key("giver-2").then_some(()))?;
            let got = lab.cookies("giver-2");
            for want in ["wide=1@example.com and below", if cfg!(windows) { "narrow=2@www.example.com" } else { "narrow=2@www.example.com and below" }, "b=2@shop.example.com and below"] {
                ensure(got.iter().any(|c| c == want), &format!("no {want} in {got:?}"))?;
            }
            lab.click(&import("nothing here"))?;
            lab.holds("$('x-err').textContent.includes('found no cookies')")?;
            lab.click("shareClose()")
        })?;
        self.check("a profile closed and opened again at once is as it was", |lab| {
            for round in 1..=5 {
                lab.settled("giver-2")?;
                let from = lab.site.seen().len();
                // In one turn, so nothing gets time to reach the disk in between.
                lab.act(|app| app.on_ui("close:giver-2").and_then(|_| app.on_ui("open:giver-2")).map_err(|e| e.to_string()))??;
                lab.asked("/in", &["sid=secret1", "seen=1"], from).map_err(|e| format!("round {round}: {e}"))?;
                lab.asked("/saw?store=kept", &["sid=secret1"], from).map_err(|e| format!("round {round}: {e}"))?;
            }
            Ok(())
        })?;
        self.check("an address entered while a profile wakes is opened", |lab| {
            for round in 1..=5 {
                lab.settled("giver-2")?;
                let from = lab.site.seen().len();
                let there = format!("go:{}/in?round{round}", lab.site.base());
                lab.act(|app| ["close:giver-2", "open:giver-2", &there].iter().try_for_each(|word| app.on_ui(word)).map_err(|e| e.to_string()))??;
                lab.asked(&format!("/in?round{round}"), &["sid=secret1"], from)?;
            }
            lab.settled("giver-2")
        })?;
        self.several()?;
        self.proxies()
    }

    /// Several profiles shared in one go, and several links taken in one by one.
    fn several(&mut self) -> Check {
        const PICK: &str = "shareOpen('giver'); $('x-more').click(); $('x-pick').querySelector('input[value=\"giver-2\"]').click(); $('x-trust').click(); $('x-make').click()";
        const LINKS: &str = "[...document.querySelectorAll('#x-list input')].map(i => i.value).join(' ')";
        self.app.sharing.pause = Some(Duration::from_millis(300));
        let open = |lab: &Lab, link: &str| -> Option<String> {
            let (id, key) = crate::share::parse_link(link)?;
            let sealed = lab.site.shares.lock().unwrap().get(&id).cloned()?;
            Some(crate::share::Shared::open(&sealed, &key).ok()?.name)
        };
        let mut links = Vec::new();
        self.check("several profiles get a link each, waiting when the server says so", |lab| {
            lab.site.limit.refuse.store(2, SeqCst);
            lab.click(PICK)?;
            lab.shows("X.view", "many")?;
            lab.shows("String($('x-many-done').hidden)", "false")?;
            links = lab.js(&format!("return {LINKS}"))?.split(' ').map(str::to_string).collect();
            let names: Vec<_> = links.iter().filter_map(|l| open(lab, l)).collect();
            ensure(names == ["giver", "giver-2"], &format!("the links hold {names:?}: {links:?}"))?;
            lab.holds("[...document.querySelectorAll('#x-list .made')].every(d => /cookie.* from .*site/.test(d.textContent))")?;
            ensure(lab.site.limit.refuse.load(SeqCst) == 0, "it did not try again")
        })?;
        self.check("several pasted links are offered one at a time", |lab| {
            lab.click("shareClose()")?;
            lab.click(&format!("$('o-add').click(); $('x-paste').value='giver: {}\\ngiver-2: {}'; $('x-paste-go').click()", links[0], links[1]))?;
            lab.shows("X.view + ' ' + $('x-count').textContent", "ask Link 1 of 2")?;
            lab.act(|app| app.share_offer(&links[1]))?;
            lab.shows("X.view + ' ' + $('x-count').textContent", "ask Link 1 of 2")?;
            lab.idle(300);
            ensure(links.iter().all(|l| open(lab, l).is_some()), "a link was fetched before the user said so")?;
            lab.click("$('x-ask-view').querySelector('[data-x=\"close\"]').click()")?;
            lab.shows("X.view + ' ' + $('x-count').textContent", "ask Link 2 of 2")?;
            lab.click("$('x-take').click()")?;
            lab.shows("X.view", "got")?;
            lab.click("$('x-accept').click()")?;
            lab.shows("X.view", "done")?;
            ensure(lab.app.names().iter().any(|n| n == "giver-2-2"), &format!("not added: {:?}", lab.app.names()))?;
            ensure(open(lab, &links[0]).is_some(), "the skipped link was used up")?;
            lab.click("shareClose()")?;
            lab.say("del:giver-2-2")
        })?;
        self.check("cancelling takes back every link", |lab| {
            lab.click(PICK)?;
            lab.shows("X.view + ' ' + $('x-many-done').hidden", "many false")?;
            let made: Vec<String> = lab.js(&format!("return {LINKS}"))?.split(' ').map(str::to_string).collect();
            ensure(made.len() == 2 && made.iter().all(|l| open(lab, l).is_some()), &format!("no two links: {made:?}"))?;
            lab.click("$('x-revoke-all').click()")?;
            lab.shows("X.view", "done")?;
            ensure(made.iter().all(|l| open(lab, l).is_none()), "a link still opens")?;
            lab.click("shareClose()")
        })?;
        self.check("stopping keeps the links already made and makes no more", |lab| {
            lab.site.limit.room.store(1, SeqCst);
            lab.click(PICK)?;
            lab.shows("String($('x-busy').textContent.startsWith('Waiting'))", "true")?;
            lab.click("$('x-stop').click()")?;
            lab.shows("X.view + ' ' + $('x-many-done').hidden", "many false")?;
            let before = lab.site.shares.lock().unwrap().len();
            lab.site.limit.room.store(usize::MAX, SeqCst);
            lab.idle(1500);
            ensure(lab.site.shares.lock().unwrap().len() == before, "a link was made after Stop")?;
            lab.holds("document.querySelectorAll('#x-list input').length === 1 && $('x-list').textContent.includes('Not shared')")?;
            lab.click("shareClose()")
        })
    }

    /// Without a proxy: a count of zero means nothing unless this page's packets are seen.
    #[cfg(target_os = "macos")]
    fn kept_a_minute(&mut self) -> Check {
        self.check("a profile put to sleep keeps its data store long enough for its cookies to be written", |lab| {
            lab.settled("giver-2")?;
            let store = lab.act(|app| {
                use wry::WebViewExtMacOS;
                objc2::rc::autoreleasepool(|_| {
                    // SAFETY: on the main thread, inside the app's loop.
                    let store = app.live.get("giver-2").map(|p| unsafe { p.view.webview().configuration().websiteDataStore() });
                    store.map(|s| objc2::rc::Weak::from_retained(&s))
                })
            })?;
            let store = store.ok_or("giver-2 has no page")?;
            lab.say("close:giver-2")?;
            lab.idle(2000);
            ensure(store.load().is_some(), "it was let go at once")?;
            // Not for ever: a held store keeps its memory, and a deleted profile's cannot be removed.
            lab.act(|_| crate::mac::quit::let_go_older(Duration::ZERO))?;
            lab.until("the store to be let go", |_, _| store.load().is_none().then_some(()))?;
            lab.say("open:giver-2")?;
            lab.settled("giver-2")
        })
    }

    fn heard(&mut self, ear: &Ear) -> Check {
        // WebKit writes a new cookie some ten seconds after the site sets it. A store let go before that, with wisp
        // then quitting, takes the sign-in with it.
        // (Not in the second-lock test, which has no profile of its own to put to sleep.)
        #[cfg(target_os = "macos")]
        if self.app.root.join("giver-2").is_dir() {
            self.kept_a_minute()?;
        }
        self.check("a page without a proxy is heard sending UDP", |lab| {
            lab.say("newprofile:bare\tnone\t\t\t\t")?;
            lab.udp(ear, "bare")?;
            lab.until("a UDP packet", |_, _| (ear.count() > 0).then_some(()))?;
            // It keeps trying while it is open, and must not be heard in the counts that follow.
            lab.say("close:bare")?;
            let (closed, mut last) = (Instant::now(), (ear.count(), Instant::now()));
            lab.until("the closed profile to fall silent", |_, _| {
                if ear.count() != last.0 {
                    last = (ear.count(), Instant::now());
                }
                (last.1.elapsed() > Duration::from_secs(3)).then_some(())
            })?;
            println!("    silent {:.1} s after its profile was closed", (last.1 - closed).as_secs_f32());
            Ok(())
        })
    }

    /// Another app would connect its own way, so a proxied page's address for one goes nowhere: asked
    /// by the page, by its `window.open` and by a frame. Each as if the user had clicked, or the browser
    /// itself drops all but the first. Should this fail, the browser's "open this app?" box stays up.
    #[cfg(windows)]
    fn no_other_apps(&mut self, name: &str) -> Check {
        use std::sync::atomic::Ordering::SeqCst;
        use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
        use windows_core::HSTRING;
        use wry::WebViewExtWindows;
        let ways = [
            ("page", "location.href='mailto:a@example.com'"),
            ("window.open", "window.open('mailto:b@example.com')"),
            ("frame", "const f=document.createElement('iframe');document.body.append(f);f.contentWindow.eval('location.href=`mailto:c@example.com`')"),
        ];
        for (way, code) in ways {
            self.check(&format!("a {name} profile's {way} opens no other app"), |lab| {
                let before = crate::win::HELD.load(SeqCst);
                let ask = format!(r#"{{"expression":"{code}","userGesture":true}}"#);
                lab.act(|app| {
                    let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
                    // SAFETY: COM call on the thread that made the webview, with strings that outlive it.
                    unsafe { app.live[name].view.webview().CallDevToolsProtocolMethod(&HSTRING::from("Runtime.evaluate"), &HSTRING::from(ask.as_str()), &done) }
                        .map_err(|e| e.to_string())
                })??;
                lab.until("the launch to be cancelled", |_, _| (crate::win::HELD.load(SeqCst) > before).then_some(()))
            })?;
        }
        Ok(())
    }

    fn silent(&mut self, name: &str) -> Check {
        self.check(&format!("a page behind a {name} proxy sends no UDP past it"), |lab| {
            // An ear of its own: a profile closed just now can still be heard retrying at another one.
            let ear = &Ear::start().ok_or("this PC has no network address")?;
            let sent = ear.count();
            lab.udp(ear, name)?;
            lab.idle(6000);
            ensure(ear.count() == sent, &format!("{} UDP packets went around the proxy", ear.count() - sent))
        })
    }

    /// Each profile twice: new, and opened again with the settings its browser wrote when it closed.
    fn second_lock(&mut self) -> Check {
        self.app.floor_mb = 0;
        self.shows("typeof shareOpen", "function")?;
        let ear = Ear::start().ok_or("this PC has no network address")?;
        self.heard(&ear)?;
        for kind in [Kind::Socks5, Kind::Http] {
            let (name, mock) = (kind.word(), relay::upstream(kind, self.site.port, "alice", "s3cret"));
            self.say(&format!("newprofile:{name}\t{name}\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
            self.silent(name)?;
            self.say(&format!("close:{name}"))?;
            self.idle(8000);
            self.silent(name)?;
        }
        Ok(())
    }

    /// A profile with a proxy that needs a login: loading, sharing, a proxy that says no, and none.
    fn proxies(&mut self) -> Check {
        let far = format!("http://{FAR}/in");
        let ear = Ear::start();
        match &ear {
            Some(ear) => self.heard(ear)?,
            None => println!("--  not checked: UDP around a proxy (this PC has no network address)"),
        }
        let mocks = [Kind::Socks5, Kind::Http].map(|kind| (kind, relay::upstream(kind, self.site.port, "alice", "s3cret")));
        for (kind, mock) in &mocks {
            let (name, port) = (kind.word(), mock.port);
            self.check(&format!("a {name} proxy with a login loads pages"), |lab| {
                let from = lab.site.seen().len();
                lab.say(&format!("newprofile:{name}\t{name}\t127.0.0.1\t{port}\talice\ts3cret"))?;
                lab.say(&format!("go:{far}"))?;
                lab.asked("/saw?store=none", &["sid=secret1"], from)?;
                ensure(mock.asked().iter().any(|a| a.contains(FAR)), "the page did not come through the proxy")?;
                lab.settled(name)
            })?;
            #[cfg(target_os = "macos")]
            self.check(&format!("what a {name} profile moves is counted"), |lab| {
                lab.shows(&format!("String((S.data.rows['{name}'] || [0])[0] > 0)"), "true")?;
                lab.click("$('o-data').click()")?;
                lab.shows(&format!("String($('dd-sites').textContent.includes('{FAR}'))"), "true")?;
                lab.click("closeData()")
            })?;
            self.check(&format!("a {name} profile's logins stay when its proxy goes and comes back"), |lab| {
                for (proxy, on) in [("none\t\t\t\t".to_string(), false), (format!("{name}\t127.0.0.1\t{port}\talice\ts3cret"), true)] {
                    lab.say(&format!("netset:{name}\t{proxy}"))?;
                    // Its logins move first. wisp gives that much longer than LIMIT on a busy PC, and then goes on without.
                    lab.within(Duration::from_secs(60), "the profile to be back", |app, _| app.live.contains_key(name).then_some(()))?;
                    let got = lab.cookies(name);
                    ensure(got.iter().any(|c| c.starts_with(&format!("sid=secret1@{FAR}"))), &format!("proxy {on}: {got:?}"))?;
                }
                let from = lab.site.seen().len();
                lab.say(&format!("go:{far}?again"))?;
                lab.asked("/in?again", &["sid=secret1"], from)?;
                lab.asked("/saw?store=kept", &["sid=secret1"], from)
            })?;
            if cfg!(windows) && ear.is_some() {
                self.silent(name)?;
            }
            #[cfg(windows)]
            self.no_other_apps(name)?;
            if cfg!(windows) {
                self.check(&format!("a page behind a {name} proxy reaches this PC only through it"), |lab| {
                    let from = lab.site.seen().len();
                    lab.say(&format!("go:http://{FAR}/local"))?;
                    lab.asked("/local", &[], from)?;
                    lab.idle(1500);
                    let reached = lab.site.seen()[from..].iter().filter(|(p, _)| p == "/leak").count();
                    let through = mock.asked().iter().filter(|a| a.contains(&format!("127.0.0.1:{}", lab.site.port))).count();
                    ensure(reached <= through, &format!("{reached} requests, {through} of them through the proxy"))
                })?;
            }
            if cfg!(windows) && *kind == Kind::Http {
                self.check("ads are stopped until the user lets a site show them", |lab| {
                    // What was not stopped reaches the proxy, which sends every name to the test's own site.
                    let ads = || mock.asked().iter().filter(|a| a.contains("doubleclick.net") || a.contains("googletagmanager.com")).count();
                    const SHIELD: &str = "[$('ads').hidden, $('ads').textContent.trim(), $('ads').getAttribute('aria-pressed')].join()";
                    let from = lab.site.seen().len();
                    lab.say(&format!("go:http://{FAR}/ads"))?;
                    lab.asked("/ads-over", &[], from)?;
                    lab.shows(SHIELD, "false,2,true")?;
                    ensure(ads() == 0, "an ad was asked for")?;
                    lab.click("$('ads').click()")?;
                    lab.until("the ads to be asked for", |_, _| (ads() == 2).then_some(()))?;
                    lab.shows(SHIELD, "false,,false")?;
                    let from = lab.site.seen().len();
                    lab.click("$('ads').click()")?;
                    lab.asked("/ads-over", &[], from)?;
                    lab.shows(SHIELD, "false,2,true")?;
                    ensure(ads() == 2, "an ad was asked for although they are stopped again")
                })?;
            }
            self.check(&format!("a {name} proxy that says no loads nothing, and says why"), |lab| {
                lab.say(&format!("netset:{name}\t{name}\t127.0.0.1\t{port}\talice\twrong"))?;
                let from = lab.site.seen().len();
                lab.say(&format!("go:{far}?refused"))?;
                lab.say(&format!("go:{}/in?direct", lab.site.base().replace("127.0.0.1", FAR)))?;
                if cfg!(windows) {
                    lab.shows("$('err').textContent.includes('rejected the login') ? 'yes' : $('err').textContent", "yes")?;
                }
                lab.idle(1500);
                let since = lab.site.seen()[from..].to_vec();
                ensure(since.is_empty(), &format!("the site was reached: {since:?}"))
            })?;
        }
        self.check("a link nobody saw is cancelled through the profile's proxy", |lab| {
            let (mock, site) = (&mocks[1].1, format!("127.0.0.1:{}", lab.site.port));
            lab.say(&format!("netset:http\thttp\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
            lab.idle(500);
            let through = || mock.asked().iter().filter(|a| a.contains(&site)).count();
            let (before, shares) = (through(), lab.site.shares.lock().unwrap().len());
            // Closed before the upload answers.
            lab.act(|app| ["share_make:http\t0\t0\t0\t1", "share_close"].iter().try_for_each(|w| app.on_ui(w).map(drop)).map_err(|e| e.to_string()))??;
            lab.until("the upload and its cancel to come through the proxy", |_, s| (through() >= before + 2 && s.shares.lock().unwrap().len() == shares).then_some(()))
        })?;
        self.check("a shared profile whose proxy stayed behind opens nothing", |lab| {
            lab.click("shareOpen('http'); $('x-proxy').click(); $('x-trust').click()")?;
            lab.holds("!$('x-proxy-note').hidden")?;
            // Through its own proxy, which must take the login again for the upload to work.
            let from = lab.site.seen().len();
            lab.say(&format!("netset:http\thttp\t127.0.0.1\t{}\talice\ts3cret", mocks[1].1.port))?;
            lab.asked("/saw", &["sid=secret1"], from)?; // its page is back
            let before = mocks[1].1.asked().len();
            lab.click("$('x-make').click()")?;
            lab.shows("X.view", "link")?;
            ensure(mocks[1].1.asked()[before..].iter().any(|a| a.contains(&format!("127.0.0.1:{}", lab.site.port))), "the upload went around the proxy")?;
            let link = lab.js("return $('x-link').value")?;
            lab.click("shareClose()")?;
            lab.paste_link(&link)?;
            lab.shows("X.view", "got")?;
            let from = lab.site.seen().len();
            lab.click("$('x-accept').click()")?;
            lab.shows("X.view", "done")?;
            lab.holds("$('x-done').textContent.includes('until you set one')")?;
            lab.idle(800);
            let since = lab.site.seen()[from..].to_vec();
            lab.shows("$('err').textContent", "")?;
            ensure(since.is_empty() && !lab.app.live.contains_key("http-2"), &format!("it opened: {since:?}"))?;
            lab.click("shareClose()")?;
            // Its proxy set, it is signed in.
            lab.say(&format!("netset:http-2\thttp\t127.0.0.1\t{}\talice\ts3cret", mocks[1].1.port))?;
            lab.say("open:http-2")?;
            lab.asked("/in", &["sid=secret1"], from)
        })
    }
}

/// Not part of the whole run, since it needs the internet: `wisp --apptest proxy-change`. A proxy set, changed or
/// taken off on a used profile takes all that it loads from then on, and what its sites saved goes along.
impl Lab {
    /// The pages are asked for by a real site's name: a browser treats this computer's own address apart, so it shows
    /// nothing about a site. Only a proxy brings that name to the server here; a request sent direct reaches the real site.
    fn proxy_change(&mut self) -> Check {
        self.check("a proxy set or changed on a profile takes all that it loads from then on, and it stays signed in", |lab| {
            const REAL: &str = "http://example.com";
            let (port, got) = kept_open().map_err(|e| e.to_string())?;
            let arrives = |lab: &mut Lab, path: &str, from: usize| lab.within(Duration::from_secs(15), path, |_, _| got.lock().unwrap()[from..].iter().any(|r| r.1 == path).then_some(())).is_ok();
            let mut wrong = Vec::new();
            for kind in [Kind::Http, Kind::Socks5] {
                let (first, then) = (relay::upstream(kind, port, "alice", "s3cret"), relay::upstream(kind, port, "alice", "s3cret"));
                let through = |mock: u16| format!("{}\t127.0.0.1\t{mock}\talice\ts3cret", kind.word());
                // The last two take the proxy off again, which moves the profile back.
                for (proxied, off, asleep) in [(false, false, false), (false, false, true), (true, false, false), (true, false, true), (true, true, false), (true, true, true)] {
                    let name = format!("kept-{}-{proxied}-{off}-{asleep}", kind.word());
                    let start = if proxied { through(first.port) } else { "none\t\t\t\t".to_string() };
                    lab.say(&format!("newprofile:{name}\t{start}"))?;
                    lab.say(&format!("go:{REAL}/{name}-one"))?;
                    lab.idle(3000);
                    lab.settled(&name)?;
                    // Signed in, and something saved, as a site would.
                    lab.act(|app| app.live.get(&name).map(|p| p.view.evaluate_script("localStorage.setItem('k','kept');document.cookie='sid=1; path=/; max-age=3600'")))?;
                    lab.idle(1000);
                    // Where it was saved. With no proxy this is the real site, which the browser may have taken to https.
                    let at = lab.act(|app| app.live.get(&name).and_then(|p| p.view.url().ok()).and_then(|url| crate::share::origin_of(&url)))?.ok_or("no page")?;
                    let open: Vec<usize> = got.lock().unwrap().iter().map(|r| r.0).collect();
                    if asleep {
                        lab.say(&format!("close:{name}"))?;
                    }
                    let asked_first = first.asked().len();
                    let from = got.lock().unwrap().len();
                    let to = if off { "none\t\t\t\t".to_string() } else { through(then.port) };
                    lab.say(&format!("netset:{name}\t{to}"))?;
                    if asleep {
                        lab.say(&format!("open:{name}"))?;
                    }
                    lab.until("the profile to be back", |app, _| (app.live.contains_key(&name) && !app.sharing.busy()).then_some(()))?;
                    lab.settled(&name)?;
                    // What is saved is read where it was saved: http and https keep theirs apart, so no page
                    // loaded now need see it.
                    let (tx, rx) = std::sync::mpsc::channel();
                    lab.act(|app| app.read_logins(&name, tx).map_err(|e| e.to_string()))??;
                    let now = lab.until("what it has saved", |_, _| rx.try_recv().ok())?;
                    let crate::syncing::Read::Now(now) = now else { return Err(format!("{name}: what it has saved could not be read")) };
                    let logins = now.logins.ok_or("no logins were read")?;
                    let saved = logins.storage.iter().any(|(o, items)| *o == at && items.iter().any(|(k, v)| k == "k" && v == "kept"));
                    let signed_in = logins.cookies.iter().any(|c| c.name == "sid");
                    if !saved || !signed_in {
                        wrong.push(format!("{name}: signed out (saved data kept: {saved}, cookie kept: {signed_in})"));
                    }
                    // With the proxy off, going direct is what was asked for.
                    if !off {
                        let path = format!("/{name}-after");
                        lab.say(&format!("go:{REAL}{path}"))?;
                        if !arrives(lab, &path, from) {
                            wrong.push(format!("{name}: went direct"));
                        } else {
                            let old = got.lock().unwrap()[from..].iter().filter(|r| open.contains(&r.0)).count();
                            let stray = first.asked().len() - asked_first;
                            if old > 0 || stray > 0 {
                                wrong.push(format!("{name}: {old} requests on a connection from before, {stray} new ones through the old proxy"));
                            }
                        }
                    }
                    lab.say(&format!("close:{name}"))?;
                }
            }
            ensure(wrong.is_empty(), &wrong.join("; "))
        })?;
        // On Windows it goes back to a folder it was in before.
        self.check("what a site deleted while the proxy was on does not come back when it is taken off", |lab| {
            let (port, _got) = kept_open().map_err(|e| e.to_string())?;
            let proxy = relay::upstream(Kind::Http, port, "alice", "s3cret");
            let at = lab.site.base();
            lab.say("newprofile:left\tnone\t\t\t\t")?;
            lab.say(&format!("go:{at}/saved"))?;
            lab.idle(1000);
            lab.settled("left")?;
            for (js, to) in [
                ("localStorage.setItem('login','old');localStorage.setItem('k','one');document.cookie='sid=1; path=/; max-age=3600'", format!("http\t127.0.0.1\t{}\talice\ts3cret", proxy.port)),
                ("localStorage.removeItem('login');localStorage.setItem('k','two')", "none\t\t\t\t".to_string()),
            ] {
                lab.act(|app| app.live.get("left").map(|p| p.view.evaluate_script(js)))?;
                lab.idle(1500);
                lab.say(&format!("netset:left\t{to}"))?;
                lab.until("the profile to be back", |app, _| (app.live.contains_key("left") && !app.sharing.busy()).then_some(()))?;
                lab.settled("left")?;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            lab.act(|app| app.read_logins("left", tx).map_err(|e| e.to_string()))??;
            let now = lab.until("what it has saved", |_, _| rx.try_recv().ok())?;
            let crate::syncing::Read::Now(now) = now else { return Err("what it has saved could not be read".into()) };
            let saved = now.logins.ok_or("no logins were read")?.storage;
            let items = saved.iter().find(|(o, _)| *o == at).map(|(_, items)| items.clone()).unwrap_or_default();
            ensure(items == [("k".to_string(), "two".to_string())], &format!("it has {items:?}"))?;
            lab.say("del:left")
        })
    }
}

/// Where the account server of the tests runs: `site/worker/dev.sh 8801 <new folder>`.
const ACCOUNTS: &str = "http://127.0.0.1:8801/api/account";

/// Two devices of one user, each an app of its own with its own folder, and a real account server.
impl Lab {
    fn accounts(&mut self, iphone: bool) -> Check {
        let api = std::env::var("WISP_ACCOUNT_API").unwrap_or_else(|_| ACCOUNTS.to_string());
        let at = api.trim_start_matches("http://").split('/').next().unwrap_or_default().to_string();
        if !at.starts_with("127.0.0.1:") || TcpStream::connect(&at).is_err() {
            ensure(!iphone, "there is no account server on this computer: run ios/mactest.sh")?;
            println!("--  not checked: accounts (needs a server on this computer: site/worker/dev.sh 8801 <new folder>)");
            return Ok(());
        }
        let base = std::env::temp_dir().join(format!("wisp-apptest-{}-accounts", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let first = self.device(&base.join("first"), &api)?;
        let before = std::mem::replace(&mut self.app, first);
        let result = if iphone { self.with_an_iphone() } else { self.two_devices(&base.join("second"), &api) };
        if result.is_err() {
            eprintln!("account: {}", self.app.account_state());
            eprintln!("panel: {:?}", self.js("return $('adlg').hidden+' '+$('adlg').innerText"));
        }
        // Whatever happened, both devices give up their profiles, with the passwords and the site data.
        for _ in 0..2 {
            let _ = self.act(|app| {
                app.share_quit();
                app.close_all();
                for name in app.names() {
                    let _ = app.remove(&name);
                }
                app.account.forget_all();
            });
            if let Some(other) = &mut self.other {
                std::mem::swap(&mut self.app, other);
            }
        }
        self.idle(500);
        self.other = None;
        self.app = before;
        let _ = fs::remove_dir_all(&base);
        result
    }

    /// Another wisp on `root`. Made inside the loop, as every web view must be: on Windows making
    /// one hands out the messages that wait, and tao panics outside its loop when one of them is its own.
    fn device(&mut self, root: &std::path::Path, api: &str) -> Result<App, String> {
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let (proxy, share) = (self.el.create_proxy(), format!("{}/api/share", self.site.base()));
        self.within_at(LIMIT, "another wisp to start", |_, _, target| {
            Some((|| {
                let window = WindowBuilder::new().with_title("wisp app test").build(target).map_err(|e| e.to_string())?;
                let mut app = App::new(Host::new(window), proxy.clone(), root.to_path_buf()).map_err(|e| e.to_string())?;
                app.account.api = Some(api.to_string());
                app.sharing.server = Some(share.clone());
                app.sharing.quiet = u64::from(u32::from_le_bytes(crate::account::random::<4>())); // two apps, one event loop
                app.floor_mb = 0;
                Ok(app)
            })())
        })?
    }

    /// The other device is in front from here on.
    fn swap(&mut self) {
        if let Some(other) = &mut self.other {
            std::mem::swap(&mut self.app, other);
        }
    }

    fn synced(&mut self) -> Check {
        self.within(Duration::from_secs(60), "a sync to end", |app, _| app.account.idle().then_some(()))
    }

    /// The other device is wisp on an iPhone: `MacTests` in ios/WispTests does its part at the same time.
    fn with_an_iphone(&mut self) -> Check {
        let (user, password) = (std::env::var("WISP_MEET").map_err(|_| "run ios/mactest.sh")?, "correct horse");
        let page = format!("{}/in", self.site.base());
        let mock = relay::upstream(Kind::Socks5, self.site.port, "alice", "s3cret");
        self.shows("typeof acct", "function")?;

        self.check("an account made here has the profiles that were here", |lab| {
            lab.app.account.free = true;
            let base = lab.site.base();
            lab.act(|app| app.open("work", Some(&format!("{base}/stay?mac"))).map_err(|e| e.to_string()))??;
            lab.asked("/stay?mac", &[], 0)?;
            lab.settled("work")?;
            lab.say(&format!("go:{page}?last"))?;
            lab.asked("/saw", &["sid=secret1", "mac=1"], 0)?;
            lab.settled("work")?;
            lab.say(&format!("newprofile:far\tsocks5\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
            lab.say(&format!("go:http://{FAR}/stay?macfar"))?;
            lab.asked("/stay?macfar", &[], 0)?;
            lab.settled("far")?;
            lab.say(&format!("go:http://{FAR}/in?far"))?;
            lab.asked("/in?far", &[], 0)?;
            lab.settled("far")?;
            // Asleep, not ended: cookies with no end date last as long as wisp runs.
            lab.say("close:work")?;
            lab.say("close:far")?;
            lab.app.account.free = false;
            lab.act(|app| app.sync(""))?;
            lab.click(&format!("$('a-new-user').value='{user}'; $('a-new-pass').value=$('a-new-pass2').value='{password}'; $('a-make-go').click()"))?;
            lab.shows("A.view", "code")?;
            lab.click("$('a-saved').click(); $('a-code-go').click()")?;
            lab.shows("A.gate", "")?;
            lab.synced()?;
            lab.act(|app| app.account.bookmarks_unsaved().map_err(|e| e.to_string()))??;
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.until("all to be sent", |app, _| (app.account.idle() && app.account.files.unsaved().is_empty()).then_some(()))?;
            lab.click("acctClose()")
        })?;
        println!("ready for the iPhone {} {}", self.site.port, mock.port);
        let (from, before) = (self.site.seen().len(), mock.asked().len());
        self.check("the iPhone takes over, and nothing stays here", |lab| {
            let end = Instant::now() + Duration::from_secs(400);
            while !lab.app.names().is_empty() {
                ensure(Instant::now() < end, "the iPhone did not come")?;
                lab.act(App::sync_look)?;
                lab.idle(500);
            }
            lab.shows("[A.gate, A.view].join()", "start,login")?;
            let phone = std::env::var("WISP_MEET_DEVICE").unwrap_or_else(|_| "iPhone".into()); // an Android phone joins the same way
            lab.holds(&format!("$('a-intro').textContent.startsWith('You logged in on {phone}')"))
        })?;
        let saw = |lab: &mut Lab, path: &str, cookies: &[&str]| {
            lab.within(Duration::from_secs(90), path, |_, site| site.seen()[from..].iter().any(|(p, c)| p == path && cookies.iter().all(|x| c.contains(x))).then_some(()))
        };
        self.check("there they open signed in, with what the sites saved, and the one with a proxy through it", |lab| {
            saw(lab, "/in?last", &["sid=secret1", "seen=1", "mac=1"])?;
            saw(lab, "/saw?store=kept", &["sid=secret1"])?;
            saw(lab, "/in?far", &["sid=secret1", "macfar=1"])?;
            ensure(mock.asked()[before..].iter().any(|a| a.contains(FAR)), "it did not go through its proxy")
        })?;
        self.check("logged in here again, all of it is back, with what changed there and the profile made there", |lab| {
            saw(lab, "/in?moved", &["sid=secret1", "mac=1", "phone=1"])?;
            saw(lab, "/in?phone", &[])?;
            saw(lab, "/saw?store=none", &["sid=secret1"])?;
            saw(lab, "/phone-done", &[])?; // and it has backed up
            lab.click(&format!("$('a-user').value='{user}'; $('a-pass').value='{password}'; $('a-login-go').click()"))?;
            lab.within(Duration::from_secs(60), "the profiles", |app, _| (app.names() == ["far", "from-phone", "work"] && app.account.idle()).then_some(()))?;
            lab.shows("A.gate", "")?;
            // The cookies with no end date: the one made here, and the one the iPhone added, in the profiles that had them.
            for (name, path, stayed) in [("work", "/in?moved", &["mac", "phone"][..]), ("from-phone", "/in?phone", &[]), ("far", "/in?far", &["macfar", "phonefar"])] {
                let (from, before) = (lab.site.seen().len(), mock.asked().len());
                lab.say(&format!("open:{name}"))?;
                let sent: Vec<String> = ["sid=secret1", "seen=1"].into_iter().map(String::from).chain(stayed.iter().map(|c| format!("{c}=1"))).collect();
                lab.asked(path, &sent.iter().map(String::as_str).collect::<Vec<_>>(), from).map_err(|e| format!("{name}: {e}"))?;
                lab.asked("/saw?store=kept", &["sid=secret1"], from).map_err(|e| format!("{name}: {e}"))?;
                lab.settled(name)?;
                let kept = lab.act(|app| app.live.get(name).and_then(|p| crate::sharing::cookies(&p.view).ok()))?.unwrap_or_default();
                for c in stayed {
                    ensure(kept.iter().any(|k| k.name == *c && k.expires == 0), &format!("{name}: {c} is gone, or has an end date now"))?;
                }
                ensure(mock.asked()[before..].iter().any(|a| a.contains(FAR)) == (name == "far"), &format!("{name} took the wrong way"))?;
            }
            Ok(())
        })
    }

    fn two_devices(&mut self, second: &std::path::Path, api: &str) -> Check {
        let hex = |n: usize| crate::account::random::<16>().iter().map(|b| format!("{b:02x}")).collect::<String>()[..n].to_string();
        let (user, password) = (format!("a{}", hex(12)), hex(20));
        let page = format!("{}/in", self.site.base());
        let far = format!("http://{FAR}/in");
        let mock = relay::upstream(Kind::Socks5, self.site.port, "alice", "s3cret");
        self.shows("typeof acct", "function")?;
        let mut code = String::new();

        self.check("someone who used wisp before is asked to make an account, and nothing opens before", |lab| {
            lab.app.account.free = true;
            lab.act(|app| app.open("work", Some(&page)).map_err(|e| e.to_string()))??;
            lab.settled("work")?;
            lab.say(&format!("newprofile:far\tsocks5\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
            lab.say(&format!("go:{far}"))?;
            lab.asked("/in", &[], 0)?;
            lab.settled("far")?;
            lab.say("close:far")?;
            lab.act(App::close_all)?;
            lab.app.account.free = false;
            lab.act(|app| app.sync(""))?;
            lab.shows("[A.gate, A.view, $('adlg').hidden, $('a-title').textContent].join()", "start,make,false,Make an account to keep using wisp")?;
            lab.holds("$('a-intro').textContent.includes('2 profiles') && !$('a-warn').hidden && $('list').inert && !!$('find').closest('[inert]')")?;
            for word in ["open:work", "newprofile:sneaky\tnone\t\t\t\t", "del:work", "restore", "share_offer:https://browser.yashnas.xyz/p/#x"] {
                lab.say(word)?;
            }
            ensure(lab.act(|app| app.load("work", None).is_err() && app.open("work", None).is_err())?, "a profile opened without an account")?;
            #[cfg(target_os = "macos")]
            lab.act(|app| drop(app.menu("nth1")))?;
            ensure(lab.app.live.is_empty() && lab.app.names() == ["far", "work"], "something happened behind the first screen")
        })?;
        self.check("an account is made, and the recovery code must be saved first", |lab| {
            lab.click(&format!("$('a-new-user').value='{user}'; $('a-new-pass').value='{password}'; $('a-new-pass2').value='other'; $('a-make-go').click()"))?;
            lab.holds("$('a-err').textContent.includes('not the same')")?;
            lab.click(&format!("$('a-new-pass').value=$('a-new-pass2').value='{password}'; $('a-make-go').click()"))?;
            lab.holds("$('a-new-pass').value === '' && $('a-new-pass2').value === ''")?;
            lab.within(Duration::from_secs(60), "the recovery code from the server", |app, _| {
                app.account_state().contains("\"gate\":\"code\"").then_some(())
            })?;
            lab.shows("[A.view, $('a-code-go').disabled].join()", "code,true")?;
            code = lab.js("return $('a-code').textContent")?;
            ensure(crate::account::recovery_read(&code).is_some(), "that is no recovery code")?;
            ensure(lab.app.live.is_empty(), "a profile opened before the code was saved")?;
            lab.click("$('a-saved').click(); $('a-code-go').click()")?;
            lab.shows("[A.gate, $('adlg').hidden, $('list').inert, $('a-code').textContent].join()", ",true,false,")?;
            lab.synced()?;
            ensure(lab.app.account.files.unsaved().is_empty(), "not everything was sent")?;
            lab.holds("$('o-acct-note').textContent.startsWith('Backed up')")
        })?;
        let from = self.site.seen().len();
        self.check("logging in on another device gets the last backup, and this one is emptied when it next looks", |lab| {
            lab.say("open:work")?;
            lab.say(&format!("go:{page}?last"))?;
            lab.asked("/in?last", &["sid=secret1"], from)?;
            lab.settled("work")?;
            lab.click("$('o-acct').click()")?;
            lab.holds("$('a-unbacked').textContent.startsWith('Not backed up yet, so only on this device: ') && $('a-unbacked').textContent.includes('work')")?;
            lab.click("$('a-sync').click()")?;
            lab.holds("!A.s.syncing && A.s.problem === ''")?;
            lab.synced()?;
            lab.click("acctClose()")?;
            let device = lab.device(second, api)?;
            lab.other = Some(std::mem::replace(&mut lab.app, device));
            lab.shows("[A.gate, A.view, $('a-title').textContent].join()", "start,make,Welcome to wisp")?;
            lab.click(&format!("$('a-which-login').click(); $('a-user').value=' {}'; $('a-pass').value='wrong password'; $('a-login-go').click()", user.to_uppercase()))?;
            lab.holds("$('a-err').textContent !== '' && !A.s.busy && $('a-pass').value === ''")?;
            // Told once: the sidebar is told the account again and again, and that does not bring it back.
            lab.click("$('a-which-make').click(); acct(A.s)")?;
            lab.shows("[A.view, $('a-err').hidden].join()", "make,true")?;
            lab.click(&format!("$('a-pass').value='{password}'; $('a-login-go').click()"))?;
            lab.shows("[A.gate, S.all.join('+')].join()", ",far+work")?;
            lab.synced()?;
            lab.swap();
            lab.act(App::sync_look)?;
            lab.within(Duration::from_secs(60), "the old device to be emptied", |app, _| (app.account.idle() && app.names().is_empty()).then_some(()))?;
            ensure(lab.app.names().is_empty() && lab.app.live.is_empty(), "the old device kept its profiles")?;
            let kept = lab.app.account.vault.load().map_err(|e| e.to_string())?;
            ensure(kept.data.is_none() && kept.old.is_none() && kept.recovery.is_none() && kept.session.is_none(), "the old device kept the account's key")?;
            lab.holds("A.gate === 'start' && A.view === 'login' && $('a-intro').textContent.startsWith('You logged in on')")?;
            lab.swap();
            ensure(lab.app.names().iter().all(|n| lab.app.waits(n)), "their logins were to wait for the first opening")
        })?;
        self.check("the profiles arrive signed in, with what the sites saved and the page they were on", |lab| {
            let from = lab.site.seen().len();
            lab.say("open:work")?;
            lab.asked("/in?last", &["sid=secret1", "seen=1"], from)?;
            lab.asked(if cfg!(any(windows, target_os = "macos")) { "/saw?store=kept" } else { "/saw" }, &["sid=secret1"], from)?;
            ensure(lab.app.active.as_deref() == Some("work") && !lab.app.waits("work"), "it is not on screen")
        })?;
        self.check("a profile with a proxy arrives locked to it", |lab| {
            let (from, before) = (lab.site.seen().len(), mock.asked().len());
            lab.say("open:far")?;
            lab.asked("/in", &["sid=secret1"], from)?;
            ensure(mock.asked()[before..].iter().any(|a| a.contains(FAR)), "it did not go through its proxy")?;
            lab.settled("far")?;
            ensure(lab.site.seen()[from..].len() <= 2, "more than the page was asked for")
        })?;
        self.check("quitting sends what changed, and the next start is logged in without the server", |lab| {
            lab.say("open:work")?;
            let from = lab.site.seen().len();
            lab.say(&format!("go:{page}?quit"))?;
            lab.asked("/in?quit", &["sid=secret1"], from)?;
            lab.settled("work")?;
            // On macOS as from the Dock: asked what AppKit asks, the answer is "later", and the rest
            // is what closing the window does.
            #[cfg(target_os = "macos")]
            let now = {
                ensure(lab.act(|_| crate::mac::quit::ask())? == crate::mac::quit::LATER, "Quit from the Dock would end wisp with that unsent")?;
                lab.until("the Quit to reach wisp", |app, _| app.by_dock.then(|| app.account.quit_now(app.sharing.moves())))?
            };
            #[cfg(not(target_os = "macos"))]
            let now = lab.act(|app| {
                app.save_awake();
                app.account_quit()
            })?;
            ensure(!now, "it did not wait for the last change")?;
            lab.within(Duration::from_secs(12), "wisp to end", |app, _| app.account.quit_now(app.sharing.moves()).then_some(()))?;
            ensure(lab.app.account.files.unsaved().is_empty(), &format!("not sent: {:?}", lab.app.account.files.unsaved()))?;
            lab.act(App::close_all)?;
            lab.idle(300);
            // Started again on the same folder, while the server cannot be reached.
            let root = lab.app.root.clone();
            let other = lab.other.take().ok_or("no other device")?;
            drop(std::mem::replace(&mut lab.app, other));
            let again = lab.device(&root, "http://127.0.0.1:9/api/account")?;
            lab.other = Some(std::mem::replace(&mut lab.app, again));
            lab.shows("typeof acct", "function")?;
            let from = lab.site.seen().len();
            lab.act(|app| app.restore().map_err(|e| e.to_string()))??;
            lab.asked("/in?quit", &["sid=secret1"], from)?;
            lab.shows("[A.gate, $('adlg').hidden, S.all.join('+')].join()", ",true,far+work")?;
            lab.act(App::sync_look)?;
            lab.holds("$('o-acct-note').textContent.startsWith('Not backed up')")?;
            ensure(lab.app.names().len() == 2, "a profile is gone")?;
            lab.app.account.api = Some(api.to_string());
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.holds("A.s.problem === '' && !A.s.syncing && /backed up|last backup/i.test($('o-acct-note').textContent) && !$('a-unbacked').hidden")?;
            lab.click("acctClose()")
        })?;
        self.check("changing the password needs the old one", |lab| {
            lab.click("$('o-acct').click(); $('a-to-password').click(); $('a-p-old').value='not this one'; $('a-p-new').value=$('a-p-new2').value='0123456789'; $('a-password-go').click()")?;
            lab.holds("A.view === 'password' && !A.s.busy && $('a-err').textContent !== ''")?;
            lab.click(&format!("$('a-p-old').value='{password}'; $('a-p-new').value=$('a-p-new2').value='{password}2'; $('a-password-go').click()"))?;
            lab.holds("A.view === 'account' && $('a-done').textContent.includes('changed')")?;
            lab.click("acctClose()")
        })?;
        self.check("logging out saves everything first and leaves nothing here", |lab| {
            lab.say("ren:work:office")?;
            lab.say("newprofile:brand-new\tnone\t\t\t\t")?;
            lab.say(&format!("go:{page}?new"))?;
            lab.asked("/in?new", &[], 0)?;
            lab.settled("brand-new")?;
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.within(Duration::from_secs(60), "the logout", |app, _| (app.names().is_empty() && app.account_state().contains("\"gate\":\"start\"")).then_some(()))?;
            lab.shows("[A.gate, A.view, $('a-title').textContent].join()", "start,make,Welcome to wisp")?;
            let left: Vec<String> = fs::read_dir(&lab.app.root).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).filter(|n| lab.app.root.join(n).is_dir()).collect();
            ensure(left.is_empty(), &format!("left: {left:?}"))
        })?;
        self.check("without the server nothing is lost, and logging out asks", |lab| {
            lab.swap();
            lab.click(&format!("$('a-user').value='{user}'; $('a-pass').value='{password}2'; $('a-login-go').click()"))?;
            lab.shows("[A.gate, S.all.join('+')].join()", ",brand-new+far+office")?;
            lab.synced()?;
            lab.app.account.api = Some("http://127.0.0.1:9/api/account".to_string());
            lab.say("open:office")?;
            lab.until("office to be open", |app, _| app.live.contains_key("office").then_some(()))?;
            lab.settled("office")?;
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            // Nobody can say that the account is still there, so everything is named, and it does not say it all changed.
            lab.shows("[A.gate, $('a-leave-ask').hidden, $('a-leave-names').textContent].join()", "leave,false,brand-newfaroffice")?;
            lab.holds("$('a-leave-head').textContent.startsWith('The backup did not get through')")?;
            ensure(lab.app.names().len() == 3, "a profile is gone")?;
            lab.click("$('a-stay-go').click()")?;
            lab.shows("A.gate", "")?;
            lab.until("office to be back", |app, _| app.live.contains_key("office").then_some(()))?;
            lab.app.account.api = Some(api.to_string());
            Ok(())
        })?;
        self.check("a shared profile without its proxy is backed up", |lab| {
            lab.click("shareOpen('far'); $('x-trust').click(); $('x-make').click()")?;
            lab.holds("$('x-err').textContent.includes('once first')")?;
            lab.click("shareClose()")?;
            let from = lab.site.seen().len();
            lab.say("open:far")?;
            lab.asked("/in", &["sid=secret1"], from)?;
            lab.settled("far")?;
            lab.click("shareOpen('far'); $('x-proxy').click(); $('x-trust').click(); $('x-make').click()")?;
            lab.shows("X.view", "link")?;
            let link = lab.js("return $('x-link').value")?;
            lab.click("shareClose()")?;
            lab.paste_link(&link)?;
            lab.shows("X.view", "got")?;
            lab.click("$('x-accept').click()")?;
            lab.shows("X.view", "done")?;
            lab.click("shareClose()")?;
            ensure(lab.app.names().iter().any(|n| n == "far-2"), "it was not added")?;
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.within(Duration::from_secs(40), "it to be sent", |app, _| (app.account.idle() && !app.account.files.unsaved().iter().any(|n| n == "far-2")).then_some(()))?;
            lab.click("acctClose()")
        })?;
        self.check("the recovery code opens the account, and a name taken on both sides stays twice", |lab| {
            lab.swap();
            lab.app.account.free = true;
            lab.act(|app| app.open("office", Some(&page)).map_err(|e| e.to_string()))??;
            lab.settled("office")?;
            lab.act(App::close_all)?;
            lab.app.account.free = false;
            lab.act(|app| app.sync(""))?;
            lab.click(&format!("$('a-which-login').click(); $('a-to-forgot').click(); $('a-f-user').value='{user}'; $('a-f-code').value='{}'; $('a-f-pass').value=$('a-f-pass2').value='{password}3'; $('a-forgot-go').click()", code.to_lowercase().replace('-', " ")))?;
            // No waiting for the other device: the code logs in at once, and that device is shut out.
            lab.within(Duration::from_secs(60), "the profiles", |app, _| (app.names() == ["brand-new", "far", "far-2", "office", "office-2"] && app.account.idle()).then_some(()))?;
            lab.shows("A.gate", "")?;
            lab.swap();
            lab.act(App::sync_look)?;
            lab.within(Duration::from_secs(60), "the other device to be logged out", |app, _| (app.account.idle() && app.account_state().contains("\"gate\":\"start\"") && app.names().is_empty()).then_some(()))?;
            lab.swap();
            let from = lab.site.seen().len();
            let refused = lab.say("open:far-2"); // Windows says why at once; either way nothing may load
            ensure(refused.as_ref().err().is_none_or(|why| why.contains(crate::network::LOCK_LOST)), &format!("another refusal: {refused:?}"))?;
            lab.idle(1500);
            ensure(lab.site.seen().len() == from && !lab.app.live.contains_key("far-2"), "a profile without its proxy opened")
        })?;
        self.check("bookmarks that could not be saved are named when logging out, and a replaced device keeps them", |lab| {
            let shared = crate::sync::SHARED;
            let unsaved = |app: &App| app.account.files.unsaved().iter().any(|n| n == shared);
            lab.act(|app| app.account.bookmarks_unsaved().map_err(|e| e.to_string()))??;
            lab.app.account.api = Some("http://127.0.0.1:9/api/account".to_string());
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.shows("[A.gate, $('a-leave-ask').hidden, [...$('a-leave-names').children].map(li => li.textContent).find(t => t.startsWith('Bookmarks'))].join()", &format!("leave,false,{shared}"))?;
            lab.click("$('a-stay-go').click()")?;
            lab.shows("A.gate", "")?;
            lab.app.account.api = Some(api.to_string());
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.until("them to be sent", |app, _| (app.account.idle() && !unsaved(app)).then_some(()))?;
            lab.click("acctClose()")?;
            // The server has some by now, so it takes no others from a device that is replaced.
            lab.act(|app| app.account.bookmarks_unsaved().map_err(|e| e.to_string()))??;
            let wire = crate::account::Net(api.to_string());
            let root = crate::account::Root::new(&user, &format!("{password}3"));
            crate::account::login(&wire, &user, &root, "Elsewhere").map_err(|e| e.text())?;
            lab.act(App::sync_look)?;
            lab.shows("[A.gate, A.view].join()", "start,login")?;
            lab.holds(&format!("$('a-intro').textContent.startsWith('You logged in on Elsewhere') && $('a-intro').textContent.endsWith('still here: {shared}.')"))?;
            ensure(lab.app.names().is_empty() && unsaved(&lab.app), "a profile stayed, or the bookmarks went")?;
            lab.click(&format!("$('a-user').value='{user}'; $('a-pass').value='{password}3'; $('a-login-go').click()"))?;
            lab.shows("[A.gate, S.all.join('+')].join()", ",brand-new+far+far-2+office+office-2")?;
            lab.synced()
        })?;
        self.check("logging out anyway removes what is here, and the account still has the rest", |lab| {
            lab.act(|app| app.account.bookmarks_unsaved().map_err(|e| e.to_string()))??;
            lab.app.account.api = Some("http://127.0.0.1:9/api/account".to_string());
            lab.say("ren:brand-new:newer")?;
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.shows("[A.gate, $('a-leave-ask').hidden].join()", "leave,false")?;
            lab.click("$('a-leave-go').click()")?;
            lab.shows("A.gate", "start")?;
            ensure(lab.app.names().is_empty(), "a profile is still here")?;
            ensure(lab.app.account.files.items().is_empty(), "the bookmarks are still here")?;
            lab.app.account.api = Some(api.to_string());
            lab.click(&format!("$('a-which-login').click(); $('a-user').value='{user}'; $('a-pass').value='{password}3'; $('a-login-go').click()"))?;
            lab.shows("[A.gate, S.all.join('+')].join()", ",brand-new+far+far-2+office+office-2")?;
            lab.synced()?;
            lab.say("open:office")?;
            lab.until("office to be open", |app, _| app.live.contains_key("office").then_some(()))
        })?;
        self.check("wisp stopped while logging out anyway removes it all, and another account gets none of it", |lab| {
            lab.act(|app| app.account.bookmarks_unsaved().map_err(|e| e.to_string()))??;
            lab.app.account.api = Some("http://127.0.0.1:9/api/account".to_string());
            lab.say("newprofile:only-here\tnone\t\t\t\t")?;
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.shows("[A.gate, $('a-leave-ask').hidden].join()", "leave,false")?;
            ensure(lab.act(|app| app.account_decide_to_leave())?, "it could not be noted")?;
            // Killed here, with everything still on the disk, and started again.
            let root = lab.app.root.clone();
            let other = lab.other.take().ok_or("no other device")?;
            drop(std::mem::replace(&mut lab.app, other));
            let again = lab.device(&root, api)?;
            lab.other = Some(std::mem::replace(&mut lab.app, again));
            lab.shows("typeof acct", "function")?;
            lab.act(App::account_start)?;
            lab.act(|app| app.sync(""))?;
            lab.shows("A.gate", "start")?;
            let next = format!("{user}x");
            lab.click(&format!("$('a-which-make').click(); $('a-new-user').value='{next}'; $('a-new-pass').value=$('a-new-pass2').value='{password}'; $('a-make-go').click()"))?;
            lab.shows("A.view", "code")?;
            lab.click("$('a-saved').click(); $('a-code-go').click()")?;
            lab.synced()?;
            ensure(lab.app.names().is_empty(), &format!("the next account got {:?}", lab.app.names()))?;
            ensure(lab.app.account.files.items().is_empty(), "the next account got the bookmarks")?;
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.within(Duration::from_secs(60), "the logout", |app, _| app.account_state().contains("\"gate\":\"start\"").then_some(()))?;
            // The first account has all it had, and not the one that was never backed up.
            lab.click(&format!("$('a-which-login').click(); $('a-user').value='{user}'; $('a-pass').value='{password}3'; $('a-login-go').click()"))?;
            lab.shows("[A.gate, S.all.join('+')].join()", ",brand-new+far+far-2+office+office-2")?;
            lab.synced()?;
            lab.say("open:office")?;
            lab.until("office to be open", |app, _| app.live.contains_key("office").then_some(()))
        })?;
        self.check("deleting the account leaves the profiles here", |lab| {
            lab.settled("office")?;
            lab.click(&format!("$('o-acct').click(); $('a-to-erase').click(); $('a-e-pass').value='{password}3'; $('a-erase-go').click()"))?;
            lab.shows("[A.gate, A.view].join()", "start,make")?;
            lab.holds("$('a-intro').textContent.includes('deleted from the server')")?;
            ensure(lab.app.account.files.unsaved().iter().any(|n| n == crate::sync::SHARED), "the bookmarks went with the account")?;
            ensure(lab.app.names() == ["brand-new", "far", "far-2", "office", "office-2"], &format!("{:?}", lab.app.names()))
        })?;
        self.check("an account made again under the same name gets them as new, and what waited opens signed in", |lab| {
            let ids = |app: &App| app.account.files.items().into_iter().filter(|i| i.name.is_some()).map(|i| i.id).collect::<Vec<_>>();
            let before = ids(&lab.app);
            ensure(lab.app.waits("office-2"), "this check needs one that waits")?;
            lab.click(&format!("$('a-new-user').value='{user}'; $('a-new-pass').value=$('a-new-pass2').value='{password}'; $('a-make-go').click()"))?;
            lab.shows("A.view", "code")?;
            lab.click("$('a-saved').click(); $('a-code-go').click()")?;
            lab.synced()?;
            let after = ids(&lab.app);
            ensure(after.len() == before.len() && !after.iter().any(|id| before.contains(id)), "an id of the old account is still used")?;
            ensure(lab.app.account.files.unsaved().iter().all(|n| lab.app.live.contains_key(n)), &format!("not sent: {:?}", lab.app.account.files.unsaved()))?;
            ensure(lab.app.waits("office-2"), "it was opened by itself")?;
            let from = lab.site.seen().len();
            lab.say("open:office-2")?;
            lab.asked("/in", &["sid=secret1"], from)
        })?;
        self.check("an account deleted from another device takes nothing from this one, which can make a new one", |lab| {
            lab.settled("office-2")?;
            let wire = crate::account::Net(api.to_string());
            let root = crate::account::Root::new(&user, &password);
            let there = crate::account::login(&wire, &user, &root, "Elsewhere").map_err(|e| e.text())?;
            let there = crate::account::Session { wire: &wire, user: &user, token: &there.session };
            there.erase(&root).map_err(|e| e.text())?;
            let names = lab.app.names();
            lab.act(App::sync_look)?;
            lab.holds("A.gate === '' && A.s.out && $('o-acct-note').textContent.includes('log in again')")?;
            ensure(lab.app.names() == names && lab.app.live.contains_key("office-2"), "a profile went, or was closed")?;
            lab.click("$('o-acct').click(); $('a-relog').click()")?;
            lab.holds("A.view === 'login' && !$('a-which').hidden")?;
            // The first screen takes over from an open dialog: there is nothing to cancel to.
            lab.click("$('a-which-make').click(); window.was = A.s; acct({ ...was, gate: 'start' })")?;
            lab.holds("A.view === 'make' && !$('adlg').querySelector('form:not([hidden]) [data-a=close]:not([hidden])')")?;
            lab.click("acct(was); $('o-acct').click(); $('a-relog').click()")?;
            lab.click(&format!("$('a-which-make').click(); $('a-new-user').value='{user}'; $('a-new-pass').value=$('a-new-pass2').value='{password}'; $('a-make-go').click()"))?;
            lab.shows("[A.gate, A.view].join()", "code,code")?;
            lab.click("$('a-saved').click(); $('a-code-go').click()")?;
            lab.synced()?;
            ensure(lab.app.names() == names, "a profile is gone")?;
            lab.holds("!A.s.out && A.s.problem === ''")
        })?;
        self.check("logging out of an account that was deleted elsewhere asks, also when all of it had been backed up", |lab| {
            lab.act(App::close_all)?;
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.until("all to be sent", |app, _| (app.account.idle() && app.account.files.unsaved().is_empty()).then_some(()))?;
            lab.click("acctClose()")?;
            let wire = crate::account::Net(api.to_string());
            let root = crate::account::Root::new(&user, &password);
            let there = crate::account::login(&wire, &user, &root, "Elsewhere").map_err(|e| e.text())?;
            crate::account::Session { wire: &wire, user: &user, token: &there.session }.erase(&root).map_err(|e| e.text())?;
            let names = lab.app.names();
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.holds("A.gate === 'leave' && !$('a-leave-ask').hidden && $('a-leave-names').textContent.includes('office-2') && $('a-leave-ask').textContent.includes('may be gone for good')")?;
            ensure(lab.app.names() == names, "logging out removed a profile without asking")?;
            lab.click("$('a-stay-go').click()")?;
            lab.holds("A.gate === '' && A.s.out")?;
            ensure(lab.app.names() == names, "a profile is gone")
        })?;
        self.check("nothing about the account went through a profile's proxy", |lab| {
            let at = api.trim_start_matches("http://").split('/').next().unwrap_or_default();
            ensure(!mock.asked().iter().any(|a| a.contains(at)), "a request went through the proxy")?;
            ensure(!lab.site.seen().iter().any(|(path, _)| path.contains("account")), "a request went to a site")
        })
    }
}

fn ensure(holds: bool, why: &str) -> Check {
    if holds { Ok(()) } else { Err(why.to_string()) }
}

/// Counts the UDP packets that reach this PC's own network address.
struct Ear {
    at: String,
    count: Arc<Mutex<usize>>,
}

impl Ear {
    fn start() -> Option<Ear> {
        // Sends nothing: it only asks which address this PC would send from.
        let probe = UdpSocket::bind("0.0.0.0:0").ok()?;
        probe.connect("192.0.2.1:9").ok()?;
        let socket = UdpSocket::bind((probe.local_addr().ok()?.ip(), 0)).ok()?;
        let ear = Ear { at: socket.local_addr().ok()?.to_string(), count: Arc::default() };
        let count = ear.count.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 2048];
            loop {
                // Windows reports a closed port at the other end as an error here: not a packet, and not the end.
                match socket.recv_from(&mut buf) {
                    Ok(_) => *count.lock().unwrap() += 1,
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Some(ear)
    }

    fn count(&self) -> usize {
        *self.count.lock().unwrap()
    }
}

/// Every way a page has to send UDP: WebRTC to a STUN and a TURN server and to the address of
/// another caller, from the page and from a new empty frame, and WebTransport.
const UDP_PAGE: &str = "<link rel=icon href='data:,'><script>(async()=>{
const at=location.search.slice(1),[ip,port]=at.split(':'),f=document.createElement('iframe');document.documentElement.append(f);
const tries=[];
for(const w of [window,f.contentWindow])tries.push((async()=>{
  const ice={iceServers:[{urls:'stun:'+at},{urls:'turn:'+at+'?transport=udp',username:'u',credential:'p'}]};
  const a=new w.RTCPeerConnection(ice),b=new w.RTCPeerConnection();a.createDataChannel('x');
  await a.setLocalDescription(await a.createOffer());await b.setRemoteDescription(a.localDescription);
  await b.setLocalDescription(await b.createAnswer());await a.setRemoteDescription(b.localDescription);
  await a.addIceCandidate({candidate:`candidate:1 1 udp 2122260223 ${ip} ${port} typ host`,sdpMid:'0',sdpMLineIndex:0});
})().then(()=>'sent',e=>String(e)));
tries.push((async()=>{new WebTransport('https://'+at+'/').ready.catch(()=>{})})().then(()=>'sent',e=>String(e)));
fetch('/udp-begun?'+encodeURIComponent((await Promise.all(tries)).join(' | ')));
})()</script>";

/// A server that keeps its connections open. It notes each request: the number of its connection, and the path.
#[allow(clippy::type_complexity)]
fn kept_open() -> std::io::Result<(u16, Arc<Mutex<Vec<(usize, String)>>>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let got: Arc<Mutex<Vec<(usize, String)>>> = Arc::default();
    let log = got.clone();
    thread::spawn(move || {
        for (n, mut s) in listener.incoming().flatten().enumerate() {
            let log = log.clone();
            thread::spawn(move || {
                let (mut head, mut byte) = (Vec::new(), [0u8]);
                while s.read(&mut byte).is_ok_and(|read| read == 1) {
                    head.push(byte[0]);
                    if !head.ends_with(b"\r\n\r\n") {
                        continue;
                    }
                    let target = String::from_utf8_lossy(&head).split(' ').nth(1).unwrap_or_default().to_string();
                    // An HTTP proxy is asked for the whole address, a tunnel only for the path: note the path either way.
                    let path = target.strip_prefix("http://").and_then(|rest| rest.find('/').map(|at| rest[at..].to_string())).unwrap_or(target);
                    head.clear();
                    log.lock().unwrap().push((n, path));
                    // The first pages sign in and save something; the last one says what is still saved.
                    let body = "<!doctype html><title>kept</title><link rel=icon href='data:,'><script>if(location.pathname.endsWith('-after'))fetch('/store-'+localStorage.getItem('k'));else if(location.pathname.startsWith('/kept-'))localStorage.setItem('k','kept')</script>";
                    let answer = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nSet-Cookie: sid=1; Path=/; HttpOnly\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    if s.write_all(answer.as_bytes()).is_err() {
                        break;
                    }
                }
            });
        }
    });
    Ok((port, got))
}

/// The site a profile signs in to, and the share server's three answers, in one.
struct Site {
    port: u16,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    shares: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    limit: Arc<Limit>,
}

/// The server's limit on new links: how many it refuses next, and how many it takes before it refuses all.
struct Limit {
    refuse: AtomicUsize,
    room: AtomicUsize,
    /// Not 0: the next answer to opening a link never arrives.
    lose: AtomicUsize,
    /// Whose each link is: the claim token of whoever opened it first.
    claims: Mutex<HashMap<String, String>>,
}

impl Limit {
    /// Uploads come one at a time, so reading and then counting down is enough.
    fn refuses(&self) -> bool {
        let refuse = self.refuse.load(SeqCst);
        if refuse > 0 {
            self.refuse.store(refuse - 1, SeqCst);
            return true;
        }
        let room = self.room.load(SeqCst);
        self.room.store(room.saturating_sub(1), SeqCst);
        room == 0
    }
}

impl Default for Limit {
    fn default() -> Limit {
        Limit { refuse: AtomicUsize::new(0), room: AtomicUsize::new(usize::MAX), lose: AtomicUsize::new(0), claims: Mutex::default() }
    }
}

impl Site {
    #[cfg(target_os = "macos")]
    fn dripped(&self) -> usize {
        DRIPPED.load(SeqCst)
    }

    fn start() -> std::io::Result<Site> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let site = Site { port: listener.local_addr()?.port(), seen: Arc::default(), shares: Arc::default(), limit: Arc::default() };
        let (seen, shares, limit) = (site.seen.clone(), site.shares.clone(), site.limit.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (seen, shares, limit) = (seen.clone(), shares.clone(), limit.clone());
                thread::spawn(move || answer(stream, &seen, &shares, &limit));
            }
        });
        Ok(site)
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Every request but the share server's: path and cookies.
    fn seen(&self) -> Vec<(String, String)> {
        self.seen.lock().unwrap().clone()
    }
}

fn answer(mut s: TcpStream, seen: &Mutex<Vec<(String, String)>>, shares: &Mutex<HashMap<String, Vec<u8>>>, limit: &Limit) -> Option<()> {
    let mut got = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    let end = loop {
        if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
        match s.read(&mut buf).ok()? {
            0 => return None,
            n => got.extend_from_slice(&buf[..n]),
        }
    };
    let head = String::from_utf8_lossy(&got[..end]).into_owned();
    let header = |name: &str| head.lines().find_map(|l| l.split_once(": ").filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_string())).unwrap_or_default();
    let mut words = head.split(' ');
    let (method, path) = (words.next()?, words.next()?);
    // Through an HTTP proxy the whole address is asked for: from its first `/` on it is the path.
    let path = path.strip_prefix("http://").map_or(path, |rest| rest.find('/').map_or("/", |at| &rest[at..])).to_string();
    let (mut status, mut more, mut body) = ("200 OK", String::new(), Vec::new());
    if let Some(rest) = path.strip_prefix("/api/share") {
        let len: usize = header("content-length").parse().unwrap_or(0);
        while got.len() < end + len {
            match s.read(&mut buf).ok()? {
                0 => return None,
                n => got.extend_from_slice(&buf[..n]),
            }
        }
        let mut shares = shares.lock().unwrap();
        let (id, action) = rest.trim_start_matches('/').split_once('/').unwrap_or((rest.trim_start_matches('/'), ""));
        let gone = br#"{"error":"This link was opened already, cancelled, or has run out, so the profile is gone."}"#.to_vec();
        match method {
            "POST" if rest.is_empty() && (limit.refuses()) => {
                (status, body) = ("429 Too Many Requests", br#"{"error":"Too many links at once. Wait a minute."}"#.to_vec());
            }
            "POST" if rest.is_empty() => {
                static MADE: AtomicUsize = AtomicUsize::new(1000);
                let id = format!("{:022}", MADE.fetch_add(1, SeqCst));
                body = format!(r#"{{"id":"{id}","revoke":"r{id}","expires":1893456000000}}"#).into_bytes();
                shares.insert(id, got[end..].to_vec());
                status = "201 Created";
            }
            // Whoever asks first has it. The answer to this can get lost on the way.
            "POST" if action == "reserve" => match shares.get(id) {
                Some(sealed) if *limit.claims.lock().unwrap().entry(id.to_string()).or_insert_with(|| header("x-wisp-claim")) == header("x-wisp-claim") => {
                    if limit.lose.swap(0, SeqCst) > 0 {
                        return None;
                    }
                    body = sealed.clone();
                }
                _ => (status, body) = ("404 Not Found", gone),
            },
            "POST" if action == "finish" => {
                shares.remove(id);
                body = br#"{"taken":true}"#.to_vec();
            }
            "POST" if action == "release" => body = br#"{"released":true}"#.to_vec(),
            _ if header("x-wisp-revoke") == format!("r{id}") => drop(shares.remove(id)),
            _ => (status, body) = ("403 Forbidden", gone),
        }
    } else {
        seen.lock().unwrap().push((path.clone(), header("cookie")));
        if path.starts_with("/local") {
            more = "Content-Type: text/html\r\n".to_string();
            body = format!("<link rel=icon href='data:,'><script>new Image().src='http://127.0.0.1:{}/leak'</script>", s.local_addr().ok()?.port()).into_bytes();
        }
        if path == "/ads" {
            more = "Content-Type: text/html\r\nCache-Control: no-store\r\n".to_string();
            body = b"<link rel=icon href='data:,'><script>Promise.all(['ad.doubleclick.net','www.googletagmanager.com'].map(h=>new Promise(r=>{const i=new Image();i.onload=i.onerror=r;i.src='http://'+h+'/x.gif?'+Math.random();document.documentElement.append(i)}))).then(()=>fetch('/ads-over'))</script>".to_vec();
        }
        // A page whose title is what follows the `?`.
        if let Some(title) = path.strip_prefix("/title?") {
            more = "Content-Type: text/html\r\n".to_string();
            let title = title.replace("%3C", "<").replace("%3E", ">").replace("%2F", "/").replace("%20", " ").replace('<', "&lt;");
            body = format!("<link rel=icon href='data:,'><title>{title}</title><p>page</p>").into_bytes();
        }
        // One that says "stay where you are", and one that never says anything.
        if path == "/none" {
            status = "204 No Content";
        }
        if path == "/never" {
            thread::sleep(Duration::from_secs(20));
            return None;
        }
        // A router's page: in only with its name and password.
        if path == "/router" {
            more = "Content-Type: text/html\r\nCache-Control: no-store\r\n".to_string();
            if header("authorization") == "Basic YWRtaW46c2VjcmV0" {
                body = b"<link rel=icon href='data:,'><title>In</title>welcome".to_vec();
            } else {
                status = "401 Unauthorized";
                more += "WWW-Authenticate: Basic realm=\"router\"\r\n";
                body = b"<link rel=icon href='data:,'><title>Out</title>no".to_vec();
            }
        }
        // Its button starts disabled, and tells the site each time it is pressed.
        if let Some(word) = path.strip_prefix("/button?") {
            more = "Content-Type: text/html\r\nCache-Control: no-store\r\n".to_string();
            body = format!("<link rel=icon href='data:,'><title>B{word}</title><button disabled onclick=\"fetch('/pressed?{word}')\">Buy</button><iframe srcdoc=\"<button onclick=&quot;parent.fetch('/pressed-in-frame')&quot;>x</button>\"></iframe>").into_bytes();
        }
        if path.starts_with("/udp?") {
            more = "Content-Type: text/html\r\n".to_string();
            body = UDP_PAGE.as_bytes().to_vec();
        }
        if let Some(name) = path.strip_prefix("/us/") {
            let (head, text) = scripts::file(name, &format!("http://{}", header("host")), &header("user-agent"));
            if name.starts_with("gone") {
                status = "404 Not Found";
            }
            more = head.to_string();
            body = text.into_bytes();
        }
        // Files: a whole one, one that never ends, and one that breaks off.
        if let Some((kind, name)) = path.trim_start_matches('/').split_once('/').filter(|p| ["dl", "drip", "cut"].contains(&p.0)) {
            let mime = if name.ends_with(".txt") { "text/plain" } else { "application/octet-stream" };
            more = format!("Content-Type: {mime}\r\nContent-Disposition: attachment; filename=\"{name}\"\r\n");
            body = b"a file".to_vec();
            if kind != "dl" {
                s.write_all(format!("HTTP/1.1 200 OK\r\n{more}Content-Length: 90000000\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
                for _ in 0..if kind == "cut" { 4 } else { 2000 } {
                    s.write_all(&[b'y'; 16384]).ok()?;
                    DRIPPED.fetch_add(1, SeqCst);
                    thread::sleep(Duration::from_millis(50));
                }
                return None;
            }
        }
        // A cookie with no end date: a browser holds one in memory, so it is the login that is easiest to lose.
        if let Some(who) = path.strip_prefix("/stay?") {
            more = format!("Content-Type: text/html\r\nSet-Cookie: {who}=1; Path=/; HttpOnly\r\n");
            body = b"<link rel=icon href='data:,'><p>stay</p>".to_vec();
        }
        if path.starts_with("/in") {
            more = "Content-Type: text/html\r\nSet-Cookie: sid=secret1; Path=/; HttpOnly; Max-Age=3600\r\nSet-Cookie: seen=1; Path=/; Max-Age=3600\r\n".to_string();
            body = b"<link rel=icon href='data:,'><p>in</p><script>fetch('/saw?store='+(localStorage.getItem('k')||'none'));localStorage.setItem('k','kept')</script>".to_vec();
        }
    }
    s.write_all(format!("HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).ok()?;
    s.write_all(&body).ok()
}
