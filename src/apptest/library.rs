//! Bookmarks, used through the sidebar as a user would.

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
        })
    }
}
