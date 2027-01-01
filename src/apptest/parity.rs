//! What the Android app does that the desktop does too: searches, the start page, a page moved to another profile.

use super::*;

impl Lab {
    pub(super) fn parity(&mut self) -> Check {
        let base = self.site.base();
        self.check("!bangs search their site, and Google is used where it is chosen", |lab| {
            for (typed, want) in [
                ("!yt cats & dogs", "https://www.youtube.com/results?search_query=cats%20%26%20dogs"),
                ("!GH wisp", "https://github.com/search?q=wisp"),
                ("!nope x", "https://duckduckgo.com/?q=!nope%20x"),
                ("two words", "https://duckduckgo.com/?q=two%20words"),
                ("example.com", "https://example.com"),
            ] {
                lab.shows(&format!("addressOf({typed:?})"), want)?;
            }
            lab.click("$('o-google').click()")?;
            lab.shows("addressOf('two words')", "https://www.google.com/search?q=two%20words")?;
            lab.until("the choice on disk", |app, _| app.root.join(".google").is_file().then_some(()))?;
            lab.click("$('o-google').click()")?;
            lab.shows("addressOf('two words')", "https://duckduckgo.com/?q=two%20words")
        })?;
        self.check("a new profile starts on the chosen page, until the search page is chosen again", |lab| {
            lab.say("newprofile:from\tnone\t\t\t\t")?;
            lab.say(&format!("go:{base}/title?start"))?;
            lab.until("the page", |app, _| (app.live.get("from")?.title.1 == "start").then_some(()))?;
            lab.settled("from")?;
            lab.click("$('o-home').click()")?;
            lab.holds("$('o-home').textContent.includes('search')")?;
            lab.say("newprofile:fresh\tnone\t\t\t\t")?;
            lab.until("the start page", |app, _| (app.live.get("fresh")?.title.1 == "start").then_some(()))?;
            lab.click("$('o-home').click()")?;
            lab.until("no start page on disk", |app, _| (!app.root.join(".home").exists()).then_some(()))
        })?;
        self.check("the page on screen opens in another profile", |lab| {
            lab.say("open:from")?;
            lab.say(&format!("go:{base}/title?moved"))?;
            lab.until("the page", |app, _| (app.live.get("from")?.title.1 == "moved").then_some(()))?;
            lab.settled("from")?;
            lab.holds("!$('o-else-box').hidden")?;
            lab.click("$('o-else').value = 'fresh'; $('o-else').onchange({ target: $('o-else') })")?;
            lab.until("the page there", |app, _| (app.active.as_deref() == Some("fresh") && app.live.get("fresh")?.title.1 == "moved").then_some(()))
        })?;
        #[cfg(target_os = "macos")]
        {
            self.check("clearing a profile signs it out of every site, and it stays", |lab| {
                lab.say("open:from")?;
                lab.say(&format!("go:{base}/title?kept"))?;
                lab.until("the page", |app, _| (app.live.get("from")?.title.1 == "kept").then_some(()))?;
                lab.settled("from")?;
                lab.say("pin:from")?;
                lab.page_runs("from", "localStorage.setItem('k', 'v'); document.cookie = 'sid=1; max-age=999'")?;
                lab.page_runs("from", "document.title = 'has ' + localStorage.getItem('k') + document.cookie")?;
                lab.until("the logins", |app, _| (app.live.get("from")?.title.1 == "has vsid=1").then_some(()))?;
                let before = fs::read(lab.app.root.join("from/store_id")).map_err(|e| e.to_string())?;
                lab.click("$('o-clear').click()")?;
                lab.holds("$('o-clear').textContent.includes('again')")?;
                lab.click("$('o-clear').click()")?;
                lab.until("another store, on the same page", |app, _| {
                    let other = fs::read(app.root.join("from/store_id")).is_ok_and(|id| id != before);
                    (other && app.live.get("from")?.title.1 == "kept").then_some(())
                })?;
                lab.settled("from")?;
                lab.page_runs("from", "document.title = 'now ' + localStorage.getItem('k') + document.cookie")?;
                lab.until("nothing left", |app, _| (app.live.get("from")?.title.1 == "now null").then_some(()))?;
                ensure(lab.app.pinned.contains("from"), "it is no longer pinned")
            })?;
            self.check("a site's own name and password box is asked in the sidebar, in each profile by itself", |lab| {
                lab.say("open:from")?;
                lab.say(&format!("go:{base}/router"))?;
                lab.shows("$('ask').hidden + '|' + $('ask-who').textContent + '|' + $('ask-pass').hidden", "false|127.0.0.1 wants a name and password:|false")?;
                lab.click("$('ask-in').value = 'admin'; $('ask-pass').value = 'secret'; $('ask-yes').click()")?;
                lab.until("to be let in", |app, _| (app.live.get("from")?.title.1 == "In").then_some(()))?;
                lab.settled("from")?;
                lab.say("open:fresh")?;
                lab.say(&format!("go:{base}/router"))?;
                lab.shows("$('ask').hidden + $('ask-pass').value", "false")?;
                lab.click("$('ask-no').click()")?;
                lab.idle(800);
                lab.holds("$('ask').hidden")?;
                ensure(lab.app.live["fresh"].title.1 != "In", "it was let in with another profile's password")
            })?;
        }
        Ok(())
    }
}
