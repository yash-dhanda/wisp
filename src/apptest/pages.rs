//! Windows: what a profile's page does on its own that `--selftest` checks on the Mac and Linux, in WebView2.

use super::*;

impl Lab {
    /// What `code` gives on the page of `name`, as JSON.
    fn in_page(&mut self, name: &str, code: &str) -> Result<String, String> {
        let slot = Arc::new(Mutex::new(None));
        let said = slot.clone();
        self.act(|app| {
            app.live[name].view.evaluate_script_with_callback(code, move |answer| *said.lock().unwrap() = Some(answer)).map_err(|e| e.to_string())
        })??;
        self.until("the page to answer", |_, _| slot.lock().unwrap().take())
    }

    fn arrive(&mut self, name: &str, title: &str) -> Check {
        let base = self.site.base();
        self.say(&format!("go:{base}/title?{title}"))?;
        self.until(title, |app, _| (app.live.get(name)?.title.1 == title).then_some(()))?;
        self.settled(name)
    }

    pub(super) fn pages(&mut self) -> Check {
        self.check("a link, form or script that wants another window gets this one, and one that names a frame gets the frame", |lab| {
            const FRAME: &str = "const f=document.createElement('iframe');f.name='box';f.src='/title?box';f.onload=()=>{f.onload=null;const d=f.contentDocument;";
            // (what it is, the page's part, whether the whole page goes there)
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
            lab.say("newprofile:windows\tnone\t\t\t\t")?;
            let mut wrong = Vec::new();
            for (n, (what, how, whole)) in WAYS.into_iter().enumerate() {
                let go = format!("/there{n}");
                lab.arrive("windows", &format!("home{n}"))?;
                let from = lab.site.seen().len();
                let (body, end) = how.strip_prefix("FRAME").map_or((how.to_string(), ""), |rest| (format!("{FRAME}{rest}"), ";document.body.append(f)"));
                lab.in_page("windows", &format!("(()=>{{{}{end};return 1}})()", body.replace("GO", &go)))?;
                let went = lab.within(Duration::from_secs(3), &go, |_, site| site.seen()[from..].iter().any(|(p, _)| p.trim_end_matches('?') == go).then_some(()));
                lab.idle(500);
                let at = lab.app.live["windows"].view.url().unwrap_or_default();
                if went.is_err() {
                    wrong.push(format!("{what} went nowhere"));
                } else if at.trim_end_matches('?').ends_with(&go) != whole {
                    wrong.push(format!("{what} ended with the page at {at}"));
                }
            }
            // Another site's frame (an ad) that asks for a window without a click does not take the page to another
            // site. (Chromium does let it send the page to an address of the page's own site.)
            lab.arrive("windows", "adhome")?;
            let base = lab.site.base();
            let from = lab.site.seen().len();
            let ad = format!("<script>open('{}/title?adthere');new Image().src='{base}/title?adran'</script>", base.replace("127.0.0.1", "localhost"));
            lab.in_page("windows", &format!("(()=>{{const f=document.createElement('iframe');f.src='data:text/html,'+encodeURIComponent({ad:?});document.body.append(f);return 1}})()"))?;
            lab.asked("/title?adran", &[], from)?;
            lab.idle(1000);
            if lab.site.seen()[from..].iter().any(|(p, _)| p == "/title?adthere") || !lab.app.live["windows"].view.url().is_ok_and(|u| u.ends_with("adhome")) {
                wrong.push("an ad's frame took the page along without a click".to_string());
            }
            ensure(wrong.is_empty(), &wrong.join("; "))?;
            lab.say("del:windows")
        })?;
        self.check("a profile named as Windows names a device has a folder, a page and its proxy", |lab| {
            for name in ["aux", "com1", "con", "lpt1", "nul", "prn"] {
                let made = lab.say(&format!("newprofile:{name}\thttp\t127.0.0.1\t9\t\t"));
                let dir = lab.app.root.join(name);
                // Which of them are devices depends on the Windows: none is made, and the user is told.
                if crate::device_path(&dir) {
                    ensure(made.is_err_and(|e| e.contains("Windows keeps")) && !lab.app.names().iter().any(|n| n == name), &format!("{name}: {:?}", lab.app.names()))?;
                    continue;
                }
                made?;
                ensure(dir.join("network").is_file() && lab.app.names().iter().any(|n| n == name), &format!("{name}: no folder, or no proxy kept in it: {:?}", lab.app.names()))?;
                lab.say(&format!("netset:{name}\tnone\t\t\t\t"))?;
                lab.arrive(name, name)?;
                lab.say(&format!("del:{name}"))?;
                ensure(!lab.app.names().iter().any(|n| n == name) && !dir.exists(), &format!("{name}: it cannot be deleted"))?;
            }
            Ok(())
        })?;
        self.check("a name in other letters is the same profile, so its proxy takes all of it", |lab| {
            let mock = relay::upstream(Kind::Http, lab.site.port, "alice", "s3cret");
            lab.say("newprofile:cases\tnone\t\t\t\t")?;
            lab.say("open:CASES")?;
            let awake: Vec<String> = lab.app.live.keys().filter(|n| n.eq_ignore_ascii_case("cases")).cloned().collect();
            ensure(awake == ["cases"] && lab.app.active.as_deref() == Some("cases"), &format!("awake are {awake:?}"))?;
            lab.say(&format!("netset:cases\thttp\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
            lab.say("open:Cases")?;
            let awake: Vec<String> = lab.app.live.keys().filter(|n| n.eq_ignore_ascii_case("cases")).cloned().collect();
            ensure(awake == ["cases"], &format!("awake are {awake:?}"))?;
            lab.say("del:cases")
        })?;
        self.check("an unpacked extension runs in a profile without a proxy, never in one with a proxy, and not once removed", |lab| {
            let folder = lab.app.root.join(".extensions").join("mark");
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let manifest = r#"{"manifest_version":3,"name":"mark","version":"1","content_scripts":[{"matches":["<all_urls>"],"js":["mark.js"],"run_at":"document_end"}]}"#;
            std::fs::write(folder.join("manifest.json"), manifest).map_err(|e| e.to_string())?;
            std::fs::write(folder.join("mark.js"), "document.documentElement.dataset.mark='yes'").map_err(|e| e.to_string())?;
            let mock = relay::upstream(Kind::Http, lab.site.port, "alice", "s3cret");
            const MARK: &str = "document.documentElement.dataset.mark||'no'";
            lab.say("newprofile:plain\tnone\t\t\t\t")?;
            lab.say(&format!("newprofile:hidden\thttp\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
            for (name, want) in [("plain", "\"yes\""), ("hidden", "\"no\"")] {
                lab.say(&format!("open:{name}"))?;
                lab.arrive(name, "one")?;
                lab.idle(1000); // an extension is added as the page is made
                lab.arrive(name, "two")?;
                let got = lab.in_page(name, MARK)?;
                ensure(got == want, &format!("{name}: {got}, expected {want}"))?;
            }
            std::fs::remove_dir_all(lab.app.root.join(".extensions")).map_err(|e| e.to_string())?;
            lab.say("close:plain")?;
            lab.say("close:hidden")?;
            lab.idle(5000); // the browser ends with its last page
            lab.say("open:plain")?;
            lab.arrive("plain", "three")?;
            let got = lab.in_page("plain", MARK)?;
            ensure(got == "\"no\"", &format!("removed, and it still runs: {got}"))?;
            lab.say("del:plain")?;
            lab.say("del:hidden")
        })?;
        self.check("workers and a canvas off the page are the profile's own too", |lab| {
            let mut pictures = Vec::new();
            for name in ["worker", "worker-2"] {
                lab.say(&format!("newprofile:{name}\tnone\t\t\t\t"))?;
                lab.arrive(name, name)?;
                let t = crate::fingerprint::traits(&crate::fingerprint::seed(&lab.app.root.join(name)).map_err(|e| e.to_string())?);
                lab.in_page(name, include_str!("../looktest.js"))?;
                let mut count = String::new();
                for _ in 0..100 {
                    count = lab.in_page(name, "Object.keys(W).length")?;
                    if count == "11" {
                        break;
                    }
                    lab.idle(100);
                }
                ensure(count == "11", &format!("{name}: {count} answers: {}", lab.in_page(name, "JSON.stringify(W)")?))?;
                let own = lab.in_page(name, "W.page")?;
                ensure(own.starts_with(&format!("\"{} {} ", t.cores, t.memory)), &format!("{name}: the page is {own}, expected {} {}", t.cores, t.memory))?;
                for kind in ["blob", "object", "module", "data", "base64", "nested", "gone"] {
                    let theirs = lab.in_page(name, &format!("W.{kind}"))?;
                    let fits = theirs == own || kind == "gone" && theirs.contains("rror");
                    ensure(fits, &format!("{name}: a {kind} worker is {theirs}, expected {own}"))?;
                }
                for (ask, want) in [("W.named", "\"n true undefined\""), ("W.kind", "\"true true true Worker 1 true true\""), ("W.call", "\"TypeError\"")] {
                    let got = lab.in_page(name, ask)?;
                    ensure(got == want, &format!("{name}: {ask} is {got}, expected {want}"))?;
                }
                pictures.push(own.split(' ').skip(2).map(str::to_string).collect::<Vec<_>>());
                lab.say(&format!("del:{name}"))?;
            }
            for way in 0..2 {
                ensure(pictures[0][way] != pictures[1][way], &format!("both profiles draw the same: {pictures:?}"))?;
            }
            Ok(())
        })
    }
}
