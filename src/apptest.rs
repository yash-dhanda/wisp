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
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder},
    platform::run_return::EventLoopExtRunReturn,
    window::WindowBuilder,
};

const LIMIT: Duration = Duration::from_secs(12);
/// A host that exists nowhere: only a proxy that maps it to the local site can load it.
const FAR: &str = "wisp-app-test.invalid";

struct Lab {
    el: EventLoop<Msg>,
    app: App,
    site: Site,
    /// Questions put to the sidebar, so each has a number of its own.
    asked: u64,
}

type Check = Result<(), String>;

/// `second`: only count UDP, with the WebRTC switches left out, so that the second lock stands alone.
pub fn run(second: bool) -> Check {
    #[cfg(windows)]
    crate::winproxy::NO_WEBRTC_SWITCH.store(second, std::sync::atomic::Ordering::Relaxed);
    let site = Site::start().map_err(|e| format!("setup: {e}"))?;
    let root = std::env::temp_dir().join(format!("wisp-apptest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    crate::stores::track();
    let el = EventLoopBuilder::<Msg>::with_user_event().build();
    let window = WindowBuilder::new().with_title("wisp app test").build(&el).map_err(|e| e.to_string())?;
    let mut app = App::new(Host::new(window), el.create_proxy(), root.clone()).map_err(|e| e.to_string())?;
    app.sharing.server = Some(format!("{}/api/share", site.base()));
    let mut lab = Lab { el, app, site, asked: 1 };
    let result = if second { lab.second_lock() } else { lab.checks() };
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
    fn until<T>(&mut self, what: &str, done: impl FnMut(&mut App, &Site) -> Option<T>) -> Result<T, String> {
        self.within(LIMIT, what, done)
    }

    fn within<T>(&mut self, limit: Duration, what: &str, mut done: impl FnMut(&mut App, &Site) -> Option<T>) -> Result<T, String> {
        let (app, site, end) = (&mut self.app, &self.site, Instant::now() + limit);
        let mut out = None;
        // macOS can return early, from the stop that ended the run before.
        while out.is_none() && Instant::now() < end {
            self.el.run_return(|event, _, flow| {
                let working = crate::may_work(&event);
                if let Event::UserEvent(msg) = event {
                    app.handle(msg);
                }
                if working && out.is_none() {
                    app.tick();
                    out = done(app, site);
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
        self.act(|app| app.on_ui(word).map(drop).map_err(|e| e.to_string()))?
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
        self.shows(&format!("({code}) ? 'yes' : 'no: ' + $('xdlg').innerText"), "yes")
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

    fn checks(&mut self) -> Check {
        let page = format!("{}/in", self.site.base());
        self.app.floor_mb = 0; // whatever RAM this PC has free, nothing goes to sleep here
        self.shows("typeof shareOpen", "function")?;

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
            if cfg!(windows) {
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
            let from = lab.site.seen().len();
            lab.click("$('x-accept').click()")?;
            lab.shows("X.view", "done")?;
            lab.asked("/in", &["sid=secret1", "seen=1"], from)?;
            lab.asked(if cfg!(windows) { "/saw?store=kept" } else { "/saw?store=none" }, &["sid=secret1"], from)?;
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
            ensure(lab.site.limit.refuse.load(SeqCst) == 0, "it did not try again")
        })?;
        self.check("several pasted links are offered one at a time", |lab| {
            lab.click("shareClose()")?;
            lab.click(&format!("$('o-add').click(); $('x-paste').value='giver: {}\\ngiver-2: {}'; $('x-paste-go').click()", links[0], links[1]))?;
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
    fn heard(&mut self, ear: &Ear) -> Check {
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

    fn silent(&mut self, ear: &Ear, name: &str) -> Check {
        self.check(&format!("a page behind a {name} proxy sends no UDP past it"), |lab| {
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
            self.silent(&ear, name)?;
            self.say(&format!("close:{name}"))?;
            self.idle(8000);
            self.silent(&ear, name)?;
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
            if cfg!(windows) && let Some(ear) = &ear {
                self.silent(ear, name)?;
            }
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
        Limit { refuse: AtomicUsize::new(0), room: AtomicUsize::new(usize::MAX) }
    }
}

impl Site {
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
        let id = rest.trim_start_matches('/').trim_end_matches("/take").to_string();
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
            "POST" => match shares.remove(&id) {
                Some(sealed) => body = sealed,
                None => (status, body) = ("404 Not Found", gone),
            },
            _ if header("x-wisp-revoke") == format!("r{id}") => drop(shares.remove(&id)),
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
        if path.starts_with("/udp?") {
            more = "Content-Type: text/html\r\n".to_string();
            body = UDP_PAGE.as_bytes().to_vec();
        }
        if path.starts_with("/in") {
            more = "Content-Type: text/html\r\nSet-Cookie: sid=secret1; Path=/; HttpOnly; Max-Age=3600\r\nSet-Cookie: seen=1; Path=/; Max-Age=3600\r\n".to_string();
            body = b"<link rel=icon href='data:,'><p>in</p><script>fetch('/saw?store='+(localStorage.getItem('k')||'none'));localStorage.setItem('k','kept')</script>".to_vec();
        }
    }
    s.write_all(format!("HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).ok()?;
    s.write_all(&body).ok()
}
