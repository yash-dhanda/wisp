//! Bookmarks and history, used through the sidebar as a user would.

use super::*;

impl Lab {
    pub(super) fn bookmarks(&mut self) -> Check {
        const MARKS: &str = "[...document.querySelectorAll('#b-marks .b-open b')].map(e => e.textContent).join()";
        let page = format!("{}/title?<b>One</b>", self.site.base());
        let other = format!("{}/title?Two", self.site.base());
        self.check("a page that asks for another address is not taken for the page there", |lab| {
            let (base, root) = (lab.site.base(), lab.app.root.clone());
            let real = format!("{base}/title?Real");
            lab.say("newprofile:spoof\tnone\t\t\t\t")?;
            for to in ["/none", "/never"] {
                lab.say(&format!("go:{real}"))?;
                lab.until("the page", |app, _| (app.live.get("spoof")?.title.1 == "Real").then_some(()))?;
                lab.settled("spoof")?;
                let from = lab.site.seen().len();
                lab.act(|app| app.live["spoof"].view.evaluate_script(&format!("location.href = '{to}'")).map_err(|e| e.to_string()))??;
                lab.asked(to, &[], from)?;
                lab.act(|app| app.live["spoof"].view.evaluate_script("document.title = 'Your bank'").map_err(|e| e.to_string()))??;
                lab.idle(700);
                lab.act(|app| app.sync(""))?;
                lab.shows("S.address + ' ' + S.sites.spoof", &format!("{real} {real}"))?;
                let past = lab.app.history("spoof");
                ensure(past.iter().all(|p| !p.0.ends_with(to)), &format!("the history has {past:?}"))?;
                // What the user enters is shown at once, before it answers. On Windows the address stays that of the
                // page there until the new one comes: WebView2 does not tell of one on its way.
                lab.say(&format!("go:{base}/never"))?;
                lab.shows("S.address", &if cfg!(windows) { real.clone() } else { format!("{base}/never") })?;
                lab.say(&format!("go:{real}"))?;
                lab.until("the page", |app, _| (app.live.get("spoof")?.title.1 == "Real").then_some(()))?;
                lab.settled("spoof")?;
                lab.act(|app| app.live["spoof"].view.evaluate_script(&format!("location.href = '{to}'")).map_err(|e| e.to_string()))??;
                lab.idle(500);
                lab.say("close:spoof")?;
                let kept = fs::read_to_string(root.join("spoof").join("last_url")).unwrap_or_default();
                ensure(kept == real, &format!("it wakes at {kept}"))?;
                lab.say("open:spoof")?;
            }
            lab.say("del:spoof")
        })?;
        self.check("a page is added to the bookmarks, listed, opened and removed", |lab| {
            lab.shows("typeof bookmarks", "function")?;
            lab.say("newprofile:reader\tnone\t\t\t\t")?;
            lab.say(&format!("go:{page}"))?;
            lab.asked("/title?%3Cb%3EOne", &[], 0)?;
            lab.settled("reader")?;
            lab.holds("!$('star').disabled && $('star').getAttribute('aria-pressed') === 'false'")?;
            lab.click("$('star').click()")?;
            lab.holds("$('star').getAttribute('aria-pressed') === 'true'")?;
            lab.say(&format!("go:{other}"))?;
            lab.holds("$('star').getAttribute('aria-pressed') === 'false'")?;
            // The menu's Cmd+D.
            #[cfg(target_os = "macos")]
            {
                lab.settled("reader")?;
                lab.act(|app| app.handle(Msg::Menu("bookmark")))?;
                lab.holds("$('star').getAttribute('aria-pressed') === 'true'")?;
            }
            #[cfg(not(target_os = "macos"))]
            lab.click("$('star').click()")?;
            lab.click("$('o-marks').click()")?;
            // Newest first, and a title is only ever text.
            lab.shows(MARKS, "Two,<b>One</b>")?;
            let from = lab.site.seen().len();
            lab.click("document.querySelectorAll('#b-marks .b-open')[1].click()")?;
            lab.asked("/title?%3Cb%3EOne", &[], from)?;
            lab.shows("String($('bdlg').hidden)", "true")?;
            lab.click("$('o-marks').click()")?;
            lab.shows(MARKS, "Two,<b>One</b>")?;
            lab.click("document.querySelector('#b-marks .b-del').click()")?;
            lab.shows(MARKS, "<b>One</b>")?;
            lab.click("$('b-close').click()")?;
            // The button takes it off again.
            lab.holds("$('star').getAttribute('aria-pressed') === 'true'")?;
            lab.click("$('star').click()")?;
            lab.holds("$('star').getAttribute('aria-pressed') === 'false'")?;
            lab.click("$('o-marks').click()")?;
            lab.shows(MARKS, "")?;
            lab.click("$('b-close').click()")?;
            lab.say("del:reader")
        })?;
        const PAST: &str = "[...document.querySelectorAll('#b-past .b-open b')].map(e => e.textContent).join()";
        self.check("each profile has a history of its own, from which a page can be removed, or all of it", |lab| {
            for (name, pages) in [("reader", &["One", "Two", "One"][..]), ("other", &["Three"])] {
                lab.say(&format!("newprofile:{name}\tnone\t\t\t\t"))?;
                for title in pages {
                    let from = lab.site.seen().len();
                    lab.say(&format!("go:{}/title?{title}", lab.site.base()))?;
                    lab.asked(&format!("/title?{title}"), &[], from)?;
                    lab.settled(name)?;
                }
            }
            lab.click("$('o-marks').click()")?;
            lab.shows(PAST, "Three")?;
            lab.click("$('b-close').click()")?;
            lab.say("open:reader")?;
            lab.click("$('o-marks').click()")?;
            // Newest first, each address once.
            lab.shows(PAST, "One,Two")?;
            lab.holds("$('b-past-head').textContent.includes('reader')")?;
            lab.click("document.querySelector('#b-past .b-del').click()")?;
            lab.shows(PAST, "Two")?;
            lab.click("$('b-close').click()")?;
            // The page on screen was forgotten: another title for it does not bring it back.
            lab.act(|app| app.live["reader"].view.evaluate_script("document.title = 'Again'").map_err(|e| e.to_string()))??;
            lab.until("the new title", |app, _| (app.live["reader"].title.1 == "Again").then_some(()))?;
            lab.click("$('o-marks').click()")?;
            lab.shows(PAST, "Two")?;
            // An address the page gives itself is a visit.
            lab.act(|app| app.live["reader"].view.evaluate_script("history.pushState(0, '', '/title?Four'); document.title = 'Four'").map_err(|e| e.to_string()))??;
            lab.until("it to be listed", |app, _| app.history("reader").first().is_some_and(|p| p.1 == "Four").then_some(()))?;
            lab.click("$('b-close').click(); $('o-marks').click()")?;
            lab.shows(PAST, "Four,Two")?;
            lab.holds("!$('b-clear').hidden")?;
            lab.click("$('b-clear').click()")?;
            lab.shows(PAST, "")?;
            lab.click("$('b-close').click()")?;
            // A page that keeps changing its title costs no write and no redraw each time, which would also take an
            // error off the screen. The last title is the one that stays.
            lab.say(&format!("go:{}/title?Five", lab.site.base()))?;
            lab.until("Five to be listed", |app, _| (app.live["reader"].loading.is_none() && app.history("reader").first().is_some_and(|p| p.1 == "Five")).then_some(()))?;
            lab.idle(300);
            let file = lab.app.root.join("reader/history");
            let on_disk = || fs::read_to_string(&file).unwrap_or_default();
            let before = on_disk();
            lab.act(|app| app.sync("Read this first."))?;
            lab.act(|app| app.live["reader"].view.evaluate_script("for (let i = 0; i < 40; i++) setTimeout(() => document.title = 'tick ' + i, i * 10)").map_err(|e| e.to_string()))??;
            lab.until("the last title", |app, _| app.history("reader").first().is_some_and(|p| p.1 == "tick 39").then_some(()))?;
            ensure(on_disk() == before, "each title was written to the disk")?;
            lab.holds("$('err').textContent.includes('Read this first.')")?;
            lab.say("close:reader")?;
            ensure(on_disk().contains("\ttick 39\n"), "the last title is lost when the profile sleeps")?;
            lab.say("open:other")?;
            lab.click("$('o-marks').click()")?;
            lab.shows(PAST, "Three")?;
            lab.click("$('b-close').click()")?;
            lab.say("del:reader")?;
            lab.say("del:other")
        })?;
        self.check("a profile is saved to a file and comes back from it, without its logins", |lab| {
            lab.say("newprofile:mover\tnone\t\t\t\t")?;
            lab.say(&format!("go:{}/title?Moved", lab.site.base()))?;
            lab.until("the page", |app, _| (app.live.get("mover")?.title.1 == "Moved").then_some(()))?;
            lab.settled("mover")?;
            lab.click("shareOpen('mover'); $('x-to-file').click()")?;
            lab.holds("$('x-done').textContent.startsWith('Saved wisp-mover.zip')")?;
            let bytes = fs::read(lab.app.root.join(".downloads/wisp-mover.zip")).map_err(|e| e.to_string())?;
            // The downloads checks count what is in this folder.
            fs::remove_file(lab.app.root.join(".downloads/wisp-mover.zip")).map_err(|e| e.to_string())?;
            lab.click("shareClose(); $('o-add').click()")?;
            let data = crate::network::base64(&bytes);
            lab.click(&format!(
                "const t = new DataTransfer(); t.items.add(new File([Uint8Array.from(atob('{data}'), c => c.charCodeAt(0))], 'p.zip')); $('x-bundle').files = t.files; $('x-bundle').onchange()"
            ))?;
            lab.holds("$('x-done').textContent.startsWith('Imported as mover-2.')")?;
            let past = lab.app.history("mover-2");
            ensure(past.first().is_some_and(|p| p.1 == "Moved"), &format!("its history is {past:?}"))?;
            let seed = |name: &str| fs::read(lab.app.root.join(name).join("fp_seed")).ok();
            ensure(seed("mover") == seed("mover-2"), "the device look changed")?;
            lab.click("shareClose()")?;
            lab.say("del:mover")?;
            lab.say("del:mover-2")
        })
    }
}
