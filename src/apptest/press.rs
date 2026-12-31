//! The script button, as the user uses it.

use super::*;

impl Lab {
    /// How often a page's button was pressed until now.
    fn presses(&self, word: &str) -> usize {
        self.site.seen().iter().filter(|(p, _)| *p == format!("/pressed?{word}")).count()
    }

    fn button_page(&mut self, name: &str, base: &str, word: &str) -> Check {
        self.say(&format!("open:{name}"))?;
        self.say(&format!("go:{base}/button?{word}"))?;
        let title = format!("B{word}");
        self.until("the page", |app, _| (app.live.get(name)?.title.1 == title).then_some(()))?;
        self.settled(name)
    }

    pub(super) fn press(&mut self) -> Check {
        let here = self.site.base();
        let there = here.replace("127.0.0.1", "localhost"); // to a browser, and to wisp, another website
        self.check("the script button presses only where it is clicked, until it is clicked again", |lab| {
            for name in ["presser", "other"] {
                lab.say(&format!("newprofile:{name}\tnone\t\t\t\t"))?;
            }
            lab.button_page("other", &here, "other")?;
            lab.button_page("presser", &here, "one")?;
            lab.idle(2600);
            ensure(lab.presses("one") == 0, "it ran before the button was clicked")?;
            lab.holds("!$('press').hidden && !$('press').disabled && $('press').getAttribute('aria-pressed') === 'false'")?;
            lab.click("$('press').click()")?;
            lab.holds("$('press').getAttribute('aria-pressed') === 'true'")?;
            lab.idle(4600);
            let n = lab.presses("one");
            ensure((2..=3).contains(&n), &format!("in 4.6 seconds the disabled button was pressed {n} times"))?;
            // On with the website, also over a new page of it.
            lab.button_page("presser", &here, "two")?;
            lab.holds("$('press').getAttribute('aria-pressed') === 'true'")?;
            lab.idle(2600);
            ensure(lab.presses("two") >= 1, "it did not go on at the next page of the website")?;
            // Another profile on the same website has nothing of it.
            lab.say("open:other")?;
            lab.holds("$('press').getAttribute('aria-pressed') === 'false'")?;
            ensure(lab.presses("other") == 0, "it runs in another profile")?;
            lab.say("open:presser")?;
            // The menu bar's item is the same button.
            #[cfg(target_os = "macos")]
            {
                lab.act(|app| app.handle(Msg::Menu("press")))?;
                lab.holds("$('press').getAttribute('aria-pressed') === 'false'")?;
                lab.act(|app| app.handle(Msg::Menu("press")))?;
                lab.holds("$('press').getAttribute('aria-pressed') === 'true'")?;
            }
            lab.click("$('press').click()")?;
            lab.holds("$('press').getAttribute('aria-pressed') === 'false'")?;
            lab.idle(300); // one that was on its way
            let n = lab.presses("two");
            lab.idle(6500);
            let more = lab.presses("two") - n;
            ensure(more == 0, &format!("clicked again it pressed {more} times more"))
        })?;
        self.check("it stops at another website, also when the user comes back", |lab| {
            lab.click("$('press').click()")?;
            lab.button_page("presser", &there, "far")?;
            lab.holds("$('press').getAttribute('aria-pressed') === 'false'")?;
            lab.idle(2600);
            ensure(lab.presses("far") == 0, "it went along to another website")?;
            lab.say("back")?;
            lab.until("the page before", |app, _| app.live.get("presser")?.page()?.contains("/button?two").then_some(()))?;
            let n = lab.presses("two");
            lab.idle(2600);
            ensure(lab.presses("two") == n && lab.presses("pressed-in-frame") == 0, "back on the first page it goes on")
        })?;
        self.check("a website on the list has it in every profile, until it is taken off", |lab| {
            lab.click("pressOpen()")?;
            lab.click("$('p-link').value = 'nonsense here'; $('p-form').requestSubmit()")?;
            lab.holds("!$('p-err').hidden && !$('p-list').children.length")?;
            lab.click("$('p-link').value = 'http://[::1]:8080/x'; $('p-form').requestSubmit()")?;
            lab.shows("[...$('p-list').querySelectorAll('b')].map(b => b.textContent).join()", "::1")?;
            lab.click("$('p-list').querySelector('button').click()")?;
            lab.holds("!$('p-list').children.length")?;
            lab.click(&format!("$('p-link').value = '{here}/some/page?x'; $('p-form').requestSubmit()"))?;
            lab.shows("[...$('p-list').querySelectorAll('b')].map(b => b.textContent).join()", "127.0.0.1")?;
            lab.click("pressClose()")?;
            let (one, two) = (lab.presses("two"), lab.presses("other"));
            lab.idle(2600);
            ensure(lab.presses("two") > one && lab.presses("other") > two, "it does not run in both profiles that were there")?;
            lab.say("close:other")?;
            lab.button_page("other", &here, "again")?;
            lab.idle(2600);
            ensure(lab.presses("again") >= 1, "it does not run in a page opened later")?;
            lab.button_page("other", &there, "unlisted")?;
            lab.idle(2600);
            ensure(lab.presses("unlisted") == 0, "it runs on a website that is not listed")?;
            let kept = crate::press::Press::load(&lab.app.root);
            ensure(kept.sites == ["127.0.0.1"], "the list is not kept")?;
            // A click stops it here and now; the list stays.
            lab.say("open:presser")?;
            lab.holds("$('press').getAttribute('aria-pressed') === 'true'")?;
            lab.click("$('press').click()")?;
            lab.holds("$('press').getAttribute('aria-pressed') === 'false'")?;
            lab.click("pressOpen()")?;
            lab.click("$('p-list').querySelector('button').click()")?;
            lab.holds("!$('p-list').children.length")?;
            lab.click("pressClose()")?;
            lab.button_page("presser", &here, "gone")?;
            lab.idle(2600);
            ensure(lab.presses("gone") == 0, "taken off the list it still runs")
        })?;
        self.check("turned off there is no button, and the list does nothing", |lab| {
            lab.say("press_add:127.0.0.1")?;
            lab.holds("$('press').getAttribute('aria-pressed') === 'true'")?;
            lab.click("pressOpen()")?;
            lab.click("$('p-have').click()")?;
            lab.holds("$('press').hidden && !$('p-have').checked")?;
            lab.click("pressClose()")?;
            let n = lab.presses("gone");
            lab.idle(2600);
            ensure(lab.presses("gone") == n, "it still runs")?;
            lab.say("press")?;
            lab.idle(2300);
            ensure(lab.presses("gone") == n, "the command got through without the button")?;
            lab.say("press_have:1")?;
            lab.say("press_del:127.0.0.1")?;
            lab.holds("!$('press').hidden")?;
            lab.say("del:presser")?;
            lab.say("del:other")
        })
    }
}
