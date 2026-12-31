//! Userscripts, from a link to a script that runs: what real ones need, on the engine they run in.

use super::*;

impl Lab {
    /// Meet the link to `file` on the site, and wait for the install panel or for an error.
    fn offered(&mut self, file: &str) -> Check {
        let base = self.site.base();
        self.say(&format!("go:{base}/us/{file}"))?;
        self.until("the script to be read", |app, _| app.hub.fetch_due().is_none().then_some(()))?;
        self.shows("$('s-inst-view').hidden ? 'no panel: ' + $('err').textContent + $('s-err').textContent : 'panel'", "panel")
    }

    fn installed(&mut self, file: &str) -> Check {
        self.offered(file)?;
        self.click("$('s-inst-go').click()")?;
        self.shows("$('s-inst-err').hidden ? $('s-inst-view').hidden + '' : $('s-inst-err').textContent", "true")?;
        self.click("$('s-close').click()")
    }

    /// What the scripts said on a page that is loaded anew.
    fn ran(&mut self, page: &str, what: &str) -> Check {
        let (base, from) = (self.site.base(), self.site.seen().len());
        self.say(&format!("go:{base}{page}"))?;
        self.until(what, |_, site| site.seen()[from..].iter().any(|(p, _)| p == what).then_some(()))
            .map_err(|e| format!("{e}; the site was asked for {:?}", self.site.seen()[from..].iter().map(|s| s.0.clone()).collect::<Vec<_>>()))
    }

    pub(super) fn scripts(&mut self) -> Check {
        let base = self.site.base();
        self.check("a script is installed from its address, and the page comes back", |lab| {
            lab.say("newprofile:scripted\tnone\t\t\t\t")?;
            lab.say(&format!("go:{base}/title?Home"))?;
            lab.asked("/title?Home", &[], 0)?;
            lab.settled("scripted")?;
            lab.installed("plain.user.js")?;
            lab.until("the page from before", |app, _| app.live.get("scripted")?.view.url().ok()?.ends_with("/title?Home").then_some(()))
        })?;
        self.check("also one whose site allows its page nothing, with the files it needs", |lab| {
            lab.installed("boxed.user.js")?;
            lab.until("the page from before", |app, _| app.live.get("scripted")?.view.url().ok()?.ends_with("/title?Home").then_some(()))
        })?;
        self.check("scripts run with their files, and one does not stop another", |lab| {
            lab.say("script_apply")?;
            lab.settled("scripted")?;
            lab.ran("/title?One", "/ran?plain")?;
            lab.ran("/title?Two", "/ran?boxed=lib+13")
        })?;
        self.check("what a script saves is there on the next page and after sleep", |lab| {
            lab.ran("/title?keep=blue", "/ran?kept=none")?;
            lab.ran("/title?Three", "/ran?kept=blue")?;
            lab.say("close:scripted")?;
            lab.say("open:scripted")?;
            lab.settled("scripted")?;
            lab.ran("/title?Four", "/ran?kept=blue")?;
            Ok(())
        })?;
        self.check("a script's menu is in the Scripts panel", |lab| {
            lab.click("$('o-scripts').click()")?;
            lab.shows("[...document.querySelectorAll('#s-items .menu')].map(b => b.textContent).join()", "Say hello,Say <b>bye</b>")?;
            let from = lab.site.seen().len();
            lab.click("document.querySelectorAll('#s-items .menu')[1].click()")?;
            lab.asked("/ran?menu=bye", &[], from)?;
            ensure(!lab.site.seen()[from..].iter().any(|(p, _)| p == "/ran?menu=hello"), "the wrong one ran")?;
            lab.click("$('s-close').click()")
        })?;
        self.check("a script that cannot be read is not installed, and wisp says why", |lab| {
            let count = lab.app.hub.library.scripts.len();
            for (file, why) in [("gone.user.js", "404"), ("lacking.user.js", "404"), ("words.user.js", "not a userscript"), ("twice.user.js", "syntax error")] {
                // Or what the one before was told passes for this one's answer, while this one is still read.
                lab.click("for (const e of ['err', 's-err', 's-inst-err']) $(e).textContent = ''")?;
                lab.say(&format!("go:{base}/us/{file}"))?;
                if file == "twice.user.js" {
                    lab.shows("$('s-inst-view').hidden + ''", "false")?;
                    lab.click("$('s-inst-go').click()")?;
                }
                lab.shows(&format!("($('err').textContent + $('s-err').textContent + $('s-inst-err').textContent).includes('{why}') ? 'told' : $('err').textContent + '/' + $('s-err').textContent"), "told")
                    .map_err(|e| format!("{file}: {e}"))?;
                ensure(lab.app.hub.library.scripts.len() == count, &format!("{file} was installed"))?;
            }
            lab.click("$('s-inst-cancel').click();$('s-close').click()")?;
            lab.say("del:scripted")
        })?;
        self.check("a profile with a proxy reads scripts through it, or not at all", |lab| {
            for kind in [Kind::Socks5, Kind::Http] {
                let (word, mock) = (kind.word(), relay::upstream(kind, lab.site.port, "alice", "s3cret"));
                let name = &format!("scripts-{word}");
                lab.say(&format!("newprofile:{name}\t{word}\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
                lab.say(&format!("go:http://{FAR}/title?Far"))?;
                lab.until("the page", |app, _| (app.live.get(name)?.title.1 == "Far").then_some(()))?;
                lab.say(&format!("go:http://{FAR}/us/boxed.user.js"))?;
                lab.shows("$('s-inst-view').hidden ? 'no panel: ' + $('err').textContent + $('s-err').textContent : 'panel'", "panel")?;
                lab.click("$('s-inst-cancel').click();$('s-close').click()")?;
                // An address this computer could reach without the proxy.
                {
                    #[cfg(target_os = "macos")]
                    let ear = downloads::Outside::start()?;
                    #[cfg(windows)]
                    let ear = Loopback::start()?;
                    lab.say(&format!("go:{}/us/boxed.user.js", ear.base))?;
                    lab.shows("$('s-inst-view').hidden ? 'no panel: ' + $('err').textContent + $('s-err').textContent : 'panel'", "panel")?;
                    lab.click("$('s-inst-cancel').click();$('s-close').click()")?;
                    ensure(ear.heard() == 0, "a script or a file it needs came round the proxy")?;
                    lab.say(&format!("netset:{name}\t{word}\t127.0.0.1\t9\talice\ts3cret"))?;
                    lab.until("the profile to wake", |app, _| app.live.contains_key(name).then_some(()))?;
                    lab.idle(500);
                    lab.say(&format!("go:{}/us/plain.user.js", ear.base))?;
// Windows may say what is wrong with the proxy instead: that line takes the place of this one.
                    lab.shows("/^Could not read the script|proxy is not working/.test($('err').textContent) + ''", "true")?;
                    lab.until("the read to be over", |app, _| app.hub.fetch_due().is_none().then_some(()))?;
                    ensure(ear.heard() == 0 && lab.app.hub.pending.is_none(), "a script came round the dead proxy")?;
                    lab.say(&format!("netset:{name}\tnone\t\t\t\t"))?;
                    lab.until("the profile to wake", |app, _| app.live.contains_key(name).then_some(()))?;
                    lab.say(&format!("go:{}/us/plain.user.js", ear.base))?;
                    lab.until("the ear to hear", |_, _| (ear.heard() > 0).then_some(()))?;
                }
                lab.say(&format!("del:{name}"))?;
            }
            Ok(())
        })
    }
}

/// Windows: a proxied profile takes 127.0.0.1 to its proxy too, and the test proxies take everything to the
/// test site, so what is heard here went round them.
#[cfg(windows)]
struct Loopback {
    base: String,
    heard: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(windows)]
impl Loopback {
    fn start() -> Result<Loopback, String> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let base = format!("http://{}", listener.local_addr().map_err(|e| e.to_string())?);
        let heard = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = heard.clone();
        thread::spawn(move || {
            for _ in listener.incoming() {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        Ok(Loopback { base, heard })
    }

    fn heard(&self) -> usize {
        self.heard.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// The site's scripts, as (type and headers, text).
pub(super) fn file(name: &str, base: &str, browser: &str) -> (&'static str, String) {
    // As raw.githubusercontent.com sends them.
    const BOXED: &str = "Content-Type: text/plain; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; sandbox\r\n\
                         X-Content-Type-Options: nosniff\r\n";
    let head = |name: &str, more: &str| format!("// ==UserScript==\n// @name {name}\n// @namespace test\n// @match *://127.0.0.1/title*\n{more}// ==/UserScript==\n");
    if !(browser.contains("Mozilla/5.0") && browser.contains("AppleWebKit/")) {
        return ("", format!("wisp gave itself away as {browser:?}"));
    }
    match name.split('?').next().unwrap_or(name) {
        "plain.user.js" => ("Content-Type: text/javascript\r\n", head("Plain", "// @grant GM_registerMenuCommand\n")
            + "fetch('/ran?plain');\nfor (const [t, w] of [['Say hello', 'hello'], ['Say <b>bye</b>', 'bye']]) GM_registerMenuCommand(t, () => fetch('/ran?menu=' + w));"),
        "lacking.user.js" => (BOXED, head("Lacking", &format!("// @require {base}/us/gone.js\n"))),
        "words.user.js" => (BOXED, "404: no such script".into()),
        // What it needs has the same name in it: each is fine alone.
        "twice.user.js" => (BOXED, head("Twice", &format!("// @require {base}/us/lib.js\n")) + "const lib = 1;"),
        // It makes a name of its own out of one that wisp gives it, as scripts that also run elsewhere do.
        "boxed.user.js" => (BOXED, head("Boxed", &format!("// @require {base}/us/lib.js\n// @resource look {base}/us/look.css\n// @grant GM_getResourceText\n// @grant GM_setValue\n// @grant GM_getValue\n"))
            + "const GM_log = () => {};\nfetch('/ran?boxed=' + lib + '+' + GM_getResourceText('look').length);\n\
               fetch('/ran?kept=' + GM_getValue('kept', 'none'));\nconst k = new URL(location.href).searchParams.get('keep'); if (k) GM_setValue('kept', k);"),
        "lib.js" => (BOXED, "const lib = 'lib';".into()),
        "look.css" => (BOXED, "a{color:blue}".into()),
        _ => ("", String::new()),
    }
}
