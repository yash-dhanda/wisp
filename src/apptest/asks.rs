//! What a page asks with `alert`, `confirm` and `prompt`: the question is in wisp's sidebar.

use super::*;

impl Lab {
    /// Have the page of `name` run `js`, which stops at its question, and not wait for it.
    fn page_asks(&mut self, name: &str, js: &str) -> Check {
        self.page_runs(name, &format!("setTimeout(() => {{ {js} }}, 0)"))
    }

    fn titled_as(&mut self, name: &str, want: &str) -> Check {
        self.until(&format!("the page of {name} to be called {want:?}"), |app, _| (app.live.get(name)?.title.1 == want).then_some(()))
    }

    pub(super) fn asks(&mut self) -> Check {
        let base = self.site.base();
        self.check("a page's questions are asked, and it gets the answers", |lab| {
            for name in ["asker", "other"] {
                lab.say(&format!("newprofile:{name}\tnone\t\t\t\t"))?;
                lab.say(&format!("go:{base}/title?Start"))?;
                lab.titled_as(name, "Start")?;
                lab.settled(name)?;
            }
            lab.say("open:asker")?;
            lab.page_asks("asker", "document.title = 'sure ' + confirm('Delete <b>all</b>?\\nReally?')")?;
            lab.shows("$('ask').hidden + '|' + $('ask-who').textContent + '|' + $('ask-text').textContent", "false|127.0.0.1 asks:|Delete <b>all</b>?\nReally?")?;
            lab.holds("$('ask-in').hidden && !$('ask-no').hidden && $('ask-more').hidden")?;
            lab.click("$('ask-yes').click()")?;
            lab.titled_as("asker", "sure true")?;
            lab.holds("$('ask').hidden")?;

            lab.page_asks("asker", "document.title = 'name ' + prompt('Your name?', 'Al')")?;
            lab.shows("$('ask').hidden + $('ask-in').value", "falseAl")?;
            lab.click("$('ask-in').value = 'Zoë \"Q\"\\t\\\\'; $('ask-yes').click()")?;
            lab.titled_as("asker", "name Zoë \"Q\" \\")?; // a title's white space is one space
            lab.page_asks("asker", "document.title = 'none ' + prompt('Again?')")?;
            lab.shows("$('ask-text').textContent", "Again?")?;
            lab.click("$('ask-no').click()")?;
            lab.titled_as("asker", "none null")
        })?;
        self.check("a page that keeps asking can be told to stop, and one not on screen is told no", |lab| {
            lab.page_asks("asker", "for (let i = 0; i < 50; i++) alert('no. ' + i); document.title = 'through ' + confirm('and now?')")?;
            lab.shows("$('ask-text').textContent + $('ask-no').hidden", "no. 0true")?;
            lab.click("$('ask-yes').click()")?;
            lab.shows("$('ask-text').textContent + $('ask-more').hidden", "no. 1false")?;
            lab.click("$('ask-hush').checked = true; $('ask-yes').click()")?;
            lab.titled_as("asker", "through false")?;
            lab.holds("$('ask').hidden")?;

            lab.page_asks("other", "document.title = 'unseen ' + confirm('hello?')")?;
            lab.titled_as("other", "unseen false")?;
            lab.holds("$('ask').hidden")
        })?;
        self.check("a question does not outlast its page being left, put to sleep or sent elsewhere", |lab| {
            lab.say("open:other")?;
            lab.page_asks("other", "document.title = 'left ' + confirm('one')")?;
            lab.shows("$('ask-text').textContent + $('ask').hidden", "onefalse")?;
            lab.say("open:asker")?;
            lab.titled_as("other", "left false")?;
            lab.holds("$('ask').hidden")?;
            lab.say("open:other")?;
            lab.page_asks("other", "document.title = 'gone ' + confirm('two')")?;
            lab.shows("$('ask-text').textContent + $('ask').hidden", "twofalse")?;
            lab.say(&format!("go:{base}/title?Elsewhere"))?;
            lab.titled_as("other", "Elsewhere")?;
            lab.settled("other")?;
            lab.page_asks("other", "confirm('three')")?;
            lab.shows("$('ask-text').textContent + $('ask').hidden", "threefalse")?;
            lab.say("close:other")?;
            lab.holds("$('ask').hidden")?;
            lab.say("del:other")?;
            lab.say("del:asker")
        })
    }
}
