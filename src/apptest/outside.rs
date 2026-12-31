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
        })
    }
}
