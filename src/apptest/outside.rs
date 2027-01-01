//! macOS: what WebKit or the system sends for a page over a connection of its own, which a profile's proxy does not cover.

use super::{downloads::Outside, *};

impl Lab {
    pub(super) fn outside(&mut self) -> Check {
        self.check("a clicked ad link's measurement does not go round the proxy", |lab| {
            // WebKit asks https on its own port, whatever port the page came from.
            let Ok(door) = TcpListener::bind("[::]:443") else {
                println!("--  not checked: something else on this Mac has port 443");
                return Ok(());
            };
            let heard = Arc::new(AtomicUsize::new(0));
            let count = heard.clone();
            thread::spawn(move || {
                for _ in door.incoming() {
                    count.fetch_add(1, SeqCst);
                }
            });
            let mock = relay::upstream(Kind::Http, lab.site.port, "alice", "s3cret");
            let ear = Outside::start()?;
            lab.say(&format!("newprofile:clicker\thttp\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
            lab.say(&format!("go:{}/title?Shop", ear.base))?;
            lab.until("the page", |app, _| (app.live.get("clicker")?.title.1 == "Shop").then_some(()))?;
            // As the user's click: WebKit counts a script the app runs as one.
            lab.page_runs("clicker", &format!("(() => {{ const a = document.createElement('a'); a.href = 'http://{FAR}/title?There'; a.setAttribute('attributionsourceid', '7'); \
                a.setAttribute('attributiondestination', 'http://{FAR}'); a.setAttribute('attributionsourcenonce', 'ABCDEFabcdef0123456789'); document.body.append(a); a.click(); }})()"))?;
            lab.until("the other page", |app, _| (app.live.get("clicker")?.title.1 == "There").then_some(()))?;
            lab.idle(2500);
            ensure(heard.load(SeqCst) == 0 && ear.heard() == 0, "the site the link was on was asked round the proxy")?;
            // A passkey for another site of the same owner makes a browser read a file of that site.
            let host = ear.base.trim_start_matches("http://").split(':').next().unwrap_or_default().to_string();
            lab.page_runs("clicker", &format!("try {{ navigator.credentials.get({{publicKey: {{challenge: new Uint8Array(16), rpId: '{host}', timeout: 2000}}}}).catch(() => {{}}); }} catch (e) {{}}"))?;
            lab.page_runs("clicker", "fetch('/shares?' + typeof navigator.share)")?;
            lab.asked("/shares?undefined", &[], 0)?;
            lab.idle(1500);
            ensure(heard.load(SeqCst) == 0, "a passkey made the system ask a site round the proxy")?;
            // Without a proxy a page may share. (That the door hears a measured click was seen before it was turned off.)
            lab.say("netset:clicker\tnone\t\t\t\t")?;
            lab.say(&format!("go:{}/title?Shop", lab.site.base()))?;
            lab.until("the page", |app, _| (app.live.get("clicker")?.title.1 == "Shop").then_some(()))?;
            lab.page_runs("clicker", "fetch('/shares?now-' + typeof navigator.share)")?;
            lab.asked("/shares?now-function", &[], 0)?;
            lab.say("del:clicker")
        })?;
        self.check("a link dropped on the sidebar does not put its page there", |lab| {
            let ear = Outside::start()?;
            for to in [format!("{}/evil", ear.base), "data:text/html,<title>evil</title>".to_string()] {
                let _ = lab.app.ui.evaluate_script(&format!("location.href = {to:?}"));
                lab.idle(1500);
                ensure(ear.heard() == 0, "the sidebar asked a site for a page")?;
                let still = lab.js("return document.title + typeof acct + typeof bookmarks")?;
                ensure(still.contains("functionfunction"), &format!("the sidebar is gone: {still}"))?;
            }
            Ok(())
        })?;
        self.check("a page whose proxy dies goes nowhere, nor when it sleeps, wakes, reloads or prints", |lab| {
            for kind in ["http", "socks5"] {
                let mock = relay::upstream(if kind == "http" { Kind::Http } else { Kind::Socks5 }, lab.site.port, "alice", "s3cret");
                let (ear, wire) = (Outside::start()?, Wire::start(mock.port)?);
                lab.say(&format!("newprofile:cut\t{kind}\t127.0.0.1\t{}\talice\ts3cret", wire.port))?;
                lab.say(&format!("go:{}/title?Busy", ear.base))?;
                lab.until("the page", |app, _| (app.live.get("cut")?.title.1 == "Busy").then_some(()))?;
                lab.page_runs("cut", &BUSY.replace("EAR", &ear.base).replace("WS", &ear.base.replace("http", "ws")))?;
                lab.idle(1500);
                let used = wire.taken.load(SeqCst);
                ensure(used >= 2 && ear.heard() == 0, &format!("before: {used} through the proxy, {} round it", ear.heard()))?;
                wire.cut();
                lab.idle(4000);
                ensure(ear.heard() == 0, &format!("{kind}: {} connections went round a proxy that died", ear.heard()))?;
                lab.page_runs("cut", "print()")?;
                lab.idle(1000);
                let _ = lab.say("reload:");
                lab.idle(2000);
                ensure(ear.heard() == 0, &format!("{kind}: a print or reload went round the proxy"))?;
                lab.say("close:cut")?;
                ensure(!lab.app.live.contains_key("cut"), "the profile is not asleep")?;
                lab.idle(1000);
                let _ = lab.say("open:cut");
                ensure(lab.app.live.contains_key("cut"), "the profile did not wake")?;
                lab.idle(4000);
                ensure(ear.heard() == 0, &format!("{kind}: woken with its proxy down it went round it"))?;
                lab.say("del:cut")?;
            }
            // The same page without a proxy is heard, so the ear would have heard it above.
            let ear = Outside::start()?;
            lab.say("newprofile:cut\tnone\t\t\t\t")?;
            lab.say(&format!("go:{}/title?Busy", lab.site.base()))?;
            lab.until("the page", |app, _| (app.live.get("cut")?.title.1 == "Busy").then_some(()))?;
            lab.page_runs("cut", &BUSY.replace("EAR", &ear.base).replace("WS", &ear.base.replace("http", "ws")))?;
            lab.idle(1500);
            ensure(ear.heard() >= 2, "without a proxy the page was not heard, so this shows nothing")?;
            lab.say("del:cut")
        })?;
        self.check("a name in other letters is the same profile, so its proxy takes all of it", |lab| {
            let mock = relay::upstream(Kind::Http, lab.site.port, "alice", "s3cret");
            let ear = Outside::start()?;
            lab.say("newprofile:cases\tnone\t\t\t\t")?;
            lab.js("$('find').value = 'Cases'; draw(); return 1")?;
            lab.shows("!!document.querySelector('.create')", "false")?;
            lab.js("$('find').value = ''; draw(); return 1")?;
            lab.say("open:CASES")?;
            let awake: Vec<String> = lab.app.live.keys().cloned().collect();
            ensure(lab.app.live.contains_key("cases") && !lab.app.live.contains_key("CASES") && lab.app.active.as_deref() == Some("cases"), &format!("awake are {awake:?}"))?;
            lab.say(&format!("go:{}/title?Busy", lab.site.base()))?;
            lab.until("the page", |app, _| (app.live.get("cases")?.title.1 == "Busy").then_some(()))?;
            lab.say(&format!("netset:cases\thttp\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
            lab.until("its proxy", |app, _| (!app.sharing.busy() && app.live.contains_key("cases")).then_some(()))?;
            lab.say(&format!("go:{}/title?Busy", ear.base))?;
            lab.idle(2000);
            ensure(ear.heard() == 0, "it went round its proxy")?;
            lab.say("del:cases")
        })?;
        self.check("nor what the newer and rarer parts of a page load", |lab| {
            let mock = relay::upstream(Kind::Socks5, lab.site.port, "alice", "s3cret");
            let mut heard = Vec::new();
            for proxy in [format!("socks5\t127.0.0.1\t{}\talice\ts3cret", mock.port), "none\t\t\t\t".to_string()] {
                let ear = Outside::start()?;
                lab.say(&format!("newprofile:rare\t{proxy}"))?;
                // From 127.0.0.1, where a page may have a shared worker and the rest that needs a secure one.
                lab.say(&format!("go:{}/title?Rare", lab.site.base()))?;
                lab.until("the page", |app, _| (app.live.get("rare")?.title.1 == "Rare").then_some(()))?;
                lab.settled("rare")?;
                lab.page_runs("rare", &RARE.replace("EAR", &ear.base).replace("WS", &ear.base.replace("http", "ws")))?;
                lab.idle(3000);
                heard.push(ear.heard());
                lab.say("del:rare")?;
            }
            ensure(heard[0] == 0, &format!("{} connections went round the proxy", heard[0]))?;
            ensure(heard[1] >= 6, &format!("without a proxy only {} were heard, so this shows little", heard[1]))
        })
    }
}

/// Between wisp and a test proxy, to be cut: then nothing listens there, and what was open is closed.
struct Wire {
    port: u16,
    taken: Arc<AtomicUsize>,
    open: Arc<std::sync::Mutex<Vec<TcpStream>>>,
    dead: Arc<std::sync::atomic::AtomicBool>,
}

impl Wire {
    fn start(to: u16) -> Result<Wire, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let wire = Wire { port: listener.local_addr().map_err(|e| e.to_string())?.port(), taken: Arc::default(), open: Arc::default(), dead: Arc::default() };
        let (taken, open, dead) = (wire.taken.clone(), wire.open.clone(), wire.dead.clone());
        thread::spawn(move || {
            for near in listener.incoming().flatten() {
                if dead.load(SeqCst) {
                    return; // the listener goes with it
                }
                let Ok(far) = TcpStream::connect(("127.0.0.1", to)) else { return };
                taken.fetch_add(1, SeqCst);
                let two = || Some((near.try_clone().ok()?, far.try_clone().ok()?));
                let (Some(kept), Some(one), Some(other)) = (two(), two(), two()) else { return };
                open.lock().unwrap().extend([kept.0, kept.1]);
                for (mut from, mut to) in [(one.0, one.1), (other.1, other.0)] {
                    thread::spawn(move || {
                        let _ = std::io::copy(&mut from, &mut to);
                        let _ = to.shutdown(std::net::Shutdown::Write);
                    });
                }
            }
        });
        Ok(wire)
    }

    fn cut(&self) {
        self.dead.store(true, SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port)); // wakes the listener, which ends
        self.open.lock().unwrap().drain(..).for_each(|s| drop(s.shutdown(std::net::Shutdown::Both)));
    }
}

/// A page that never stops asking.
const BUSY: &str = r#"(() => {
  let n = 0;
  document.body.insertAdjacentHTML('beforeend', '<style>@media print { body { background: url(EAR/print.png) } }</style>');
  setInterval(() => {
    n++;
    fetch('EAR/fetch' + n, { mode: 'no-cors' }).catch(() => {});
    new Image().src = 'EAR/image' + n;
    navigator.sendBeacon('EAR/beacon' + n, 'x');
    try { new WebSocket('WS/ws' + n); } catch (e) {}
    const l = document.createElement('link'); l.rel = 'preconnect'; l.href = 'EAR'; document.head.append(l);
  }, 300);
  addEventListener('pagehide', () => navigator.sendBeacon('EAR/bye', 'x'));
})()"#;

/// Each to an address of the ear. What a page may not do is not done, and nothing depends on one of them.
const RARE: &str = r#"(() => {
const add = (tag, set, to) => { const e = document.createElement(tag); Object.assign(e, set); (to || document.head).append(e); return e; };
const tries = [
  () => add('script', { type: 'speculationrules', textContent: JSON.stringify({ prefetch: [{ source: 'list', urls: ['EAR/speculated'] }], prerender: [{ source: 'list', urls: ['EAR/prerendered'] }] }) }),
  () => add('link', { rel: 'manifest', href: 'EAR/manifest.json' }),
  () => add('style', { textContent: "@import url('EAR/imported.css'); body { cursor: url('EAR/cursor.png'), auto; background: image-set(url('EAR/set.png') 1x) } @media print { body { background: url('EAR/print.png') } }" }),
  () => new SharedWorker(URL.createObjectURL(new Blob(["fetch('EAR/shared', {mode: 'no-cors'})"]))),
  () => new Worker(URL.createObjectURL(new Blob(["try { importScripts('EAR/imported.js') } catch (e) {} ; new WebSocket('WS/worker-ws'); new EventSource('EAR/worker-events')"]))),
  () => { const m = add('model', {}, document.body); m.innerHTML = "<source src='EAR/thing.usdz' type='model/vnd.usdz+zip'>"; },
  () => { navigator.mediaSession.metadata = new MediaMetadata({ title: 'x', artwork: [{ src: 'EAR/art.png' }] }); },
  () => { document.body.insertAdjacentHTML('beforeend', "<svg><image href='EAR/svg.png'/><use href='EAR/use.svg#a'/></svg><embed src='EAR/embedded.pdf' type='application/pdf'><input type=image src='EAR/input.png'><picture><source srcset='EAR/picture.png'><img></picture>"); },
  () => CSS.paintWorklet && CSS.paintWorklet.addModule('EAR/paint.js'),
  () => new AudioContext().audioWorklet.addModule('EAR/audio.js'),
  () => import('EAR/module.js').catch(() => {}),
  () => new FontFace('f', "url('EAR/face.woff2')").load().catch(() => {}),
  () => { const v = add('video', { muted: true }, document.body); v.src = 'EAR/movie.mov'; v.load(); },
  () => { const i = add('iframe', {}, document.body); i.srcdoc = "<base href='EAR/'><img src='based.png'><link rel=preconnect href='EAR'>"; },
];
for (const t of tries) { try { t(); } catch (e) {} }
})()"#;
