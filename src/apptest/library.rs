//! Bookmarks and history, used through the sidebar as a user would.

use super::*;

impl Lab {
    pub(super) fn bookmarks(&mut self) -> Check {
        const MARKS: &str = "[...document.querySelectorAll('#b-marks .b-open b')].map(e => e.textContent).join()";
        let page = format!("{}/title?<b>One</b>", self.site.base());
        let other = format!("{}/title?Two", self.site.base());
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
            lab.say("open:other")?;
            lab.click("$('o-marks').click()")?;
            lab.shows(PAST, "Three")?;
            lab.click("$('b-close').click()")?;
            lab.say("del:reader")?;
            lab.say("del:other")
        })
    }
}
