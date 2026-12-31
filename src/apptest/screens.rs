//! `wisp --apptest screens`: the account screens where things go wrong, as a user meets them: wisp
//! stopped while the recovery code is up, a server that is unreachable, silent or gone halfway, and
//! what was typed wrong. Needs the account server on this computer (`WISP_ACCOUNT_API`).

use super::upgrade::{Fate, Way};
use super::*;
use std::path::Path;

const LONG: Duration = Duration::from_secs(60);

impl Lab {
    pub(super) fn screens(&mut self) -> Check {
        let server = std::env::var("WISP_ACCOUNT_API").unwrap_or_else(|_| ACCOUNTS.to_string());
        let at = server.trim_start_matches("http://").split('/').next().unwrap_or_default().to_string();
        if !at.starts_with("127.0.0.1:") || TcpStream::connect(&at).is_err() {
            println!("--  not checked: screens (needs a server on this computer: site/worker/dev.sh 8801 <new folder>)");
            return Ok(());
        }
        let base = std::env::temp_dir().join(format!("wisp-apptest-{}-screens", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let way = Way::start(&server).map_err(|e| e.to_string())?;
        let mut made: Vec<App> = Vec::new();
        let result = self.when_things_go_wrong(&base, &way, &mut made);
        if result.is_err() {
            eprintln!("account: {}", self.app.account_state());
        }
        self.give_up(&base, made);
        result
    }

    /// What the screen says went wrong, once the request is over.
    fn told(&mut self) -> Result<String, String> {
        self.within(LONG, "the answer", |app, _| app.account_state().contains("\"busy\":\"\"").then_some(()))?;
        self.holds("!A.s.busy && !$('a-err').hidden")?;
        self.js("return $('a-err').textContent")
    }

    /// Told in words, on the view it was asked from, and no password or code is left in the page.
    fn refused(&mut self, view: &str, word: &str) -> Check {
        let told = self.told()?;
        ensure(told.contains(word) && !told.contains("os error"), &format!("it says: {told}"))?;
        self.shows("[A.view, A_PASS.some(id => $(id).value)].join()", &format!("{view},false"))
    }

    fn when_things_go_wrong(&mut self, base: &Path, way: &Way, made: &mut Vec<App>) -> Check {
        let hex = |n: usize| crate::account::random::<16>().iter().map(|b| format!("{b:02x}")).collect::<String>()[..n].to_string();
        let (user, password) = (format!("s{}", hex(12)), hex(20));
        let (first, second) = (base.join("first"), base.join("second"));
        let code_of = "return $('a-code').textContent";
        let login = |password: &str| format!("$('a-which-login').click(); $('a-user').value='{user}'; $('a-pass').value='{password}'; $('a-login-go').click()");
        let forgot = |code: &str, new: &str| format!("$('a-which-login').click(); $('a-to-forgot').click(); $('a-f-user').value='{user}'; $('a-f-code').value='{code}'; $('a-f-pass').value=$('a-f-pass2').value='{new}'; $('a-forgot-go').click()");
        let mut code = String::new();

        self.check("with the server unreachable, the first screens say so and keep nothing typed", |lab| {
            lab.start_on(&first, &way.api, made)?;
            lab.shows("[A.gate, A.view].join()", "start,make")?;
            // The question about the script button: on already, and one choice on both screens.
            lab.holds("document.querySelector('#a-make-view .a-press').checked && document.querySelector('#a-login-view .a-press').checked")?;
            lab.click("document.querySelector('#a-make-view .a-press').click()")?;
            lab.holds("S.press.have === false && !document.querySelector('#a-login-view .a-press').checked")?;
            ensure(!crate::press::Press::load(&lab.app.root).have, "the choice is not kept")?;
            lab.click("document.querySelector('#a-login-view .a-press').click()")?;
            lab.holds("S.press.have === true && document.querySelector('#a-make-view .a-press').checked")?;
            way.set(|_, _| Fate::Unheard);
            lab.make(&user, &password)?;
            lab.refused("make", "server")?;
            lab.click(&login(&password))?;
            lab.refused("login", "server")?;
            lab.click(&forgot("AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA", &password))?;
            lab.refused("forgot", "server")?;
            // Escape does not get past the first screen.
            lab.click("$('a-forgot-view').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))")?;
            lab.shows("[A.gate, $('adlg').hidden].join()", "start,false")?;
            way.mend();
            Ok(())
        })?;
        self.check("wisp stopped while the recovery code is up shows the same code again, and opens nothing before it is saved", |lab| {
            lab.click("$('a-f-back').click()")?;
            lab.make(&user, &password)?;
            lab.within(LONG, "the recovery code", |app, _| app.account_state().contains("\"gate\":\"code\"").then_some(()))?;
            lab.shows("A.view", "code")?;
            code = lab.js(code_of)?;
            ensure(crate::account::recovery_read(&code).is_some(), "that is no recovery code")?;
            lab.start_on(&first, &way.api, made)?;
            lab.shows("[A.gate, A.view, $('a-code-go').disabled, $('list').inert].join()", "code,code,true,true")?;
            ensure(lab.js(code_of)? == code, "another code")?;
            lab.say("newprofile:early\tnone\t\t\t\t")?;
            ensure(lab.app.names().is_empty(), "a profile was made behind the code")?;
            lab.click("$('a-saved').click(); $('a-code-go').click()")?;
            lab.shows("[A.gate, $('a-code').textContent].join()", ",")?;
            lab.say("newprofile:work\tnone\t\t\t\t")?;
            lab.say(&format!("go:{}/in?work", lab.site.base()))?;
            lab.asked("/in?work", &[], 0)?;
            lab.settled("work")?;
            lab.say("close:work")?;
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.within(LONG, "it to be sent", |app, _| (app.account.idle() && app.account.files.unsaved().is_empty()).then_some(()))?;
            lab.click("acctClose()")?;
            // Started again after that, the code is gone for good.
            lab.start_on(&first, &way.api, made)?;
            lab.shows("[A.gate, A.s.code, S.all.join()].join()", ",,work")
        })?;
        self.check("changing the password or deleting the account without the server changes nothing", |lab| {
            way.set(|_, _| Fate::Unheard);
            lab.click(&format!("$('o-acct').click(); $('a-to-password').click(); $('a-p-old').value='{password}'; $('a-p-new').value=$('a-p-new2').value='{password}-new'; $('a-password-go').click()"))?;
            lab.refused("password", "server")?;
            lab.click(&format!("acctView('erase'); $('a-e-pass').value='{password}'; $('a-erase-go').click()"))?;
            lab.refused("erase", "server")?;
            way.mend();
            lab.click("$('a-e-pass').value='not the password'; $('a-erase-go').click()")?;
            lab.refused("erase", "password")?;
            ensure(lab.app.names() == ["work"] && lab.app.account.gate_is(""), "something changed")?;
            lab.click("acctClose()")
        })?;
        self.check("a logout the server does not hear can be tried again, and then finishes", |lab| {
            way.set(|_, _| Fate::Unheard);
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.holds("A.gate === 'leave' && !$('a-leave-ask').hidden && $('a-leave-names').textContent.includes('work')")?;
            way.mend();
            lab.click("$('a-retry').click()")?;
            lab.within(LONG, "the logout", |app, _| (app.names().is_empty() && app.account_state().contains("\"gate\":\"start\"")).then_some(()))?;
            lab.shows("[A.gate, A.view].join()", "start,make")
        })?;
        self.check("a taken name, a wrong password and a wrong recovery code are each said in words", |lab| {
            lab.make(&user, &password)?;
            lab.refused("make", "taken")?;
            lab.click(&login("not the password"))?;
            lab.refused("login", "password")?;
            lab.click(&forgot("AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA", &password))?;
            lab.refused("forgot", "code")?;
            lab.click(&forgot("too short", &password))?;
            lab.refused("forgot", "32")?;
            lab.click("$('a-f-back').click()")
        })?;
        self.check("a login cut off before the profiles arrive can be tried again, also after a restart", |lab| {
            way.set(|_, path| if path.ends_with("/records") { Fate::Broken } else { Fate::Pass });
            lab.start_on(&second, &way.api, made)?;
            lab.click(&login(&password))?;
            lab.holds("A.gate === 'pull' && A.view === 'wait' && !$('a-again').hidden && !$('a-skip').hidden && $('a-wait-note').textContent.includes('did not work yet')")?;
            // Started again while it is still so: the same screen, not an empty wisp that looks logged in.
            lab.start_on(&second, &way.api, made)?;
            lab.holds("A.gate === 'pull' && A.view === 'wait' && !$('a-again').hidden")?;
            way.mend();
            lab.click("$('a-again').click()")?;
            lab.within(LONG, "the profile", |app, _| (app.names() == ["work"] && app.account.idle()).then_some(()))?;
            lab.shows("[A.gate, $('adlg').hidden, S.all.join()].join()", ",true,work")
        })?;
        self.check("\"Use wisp now\" on a half-finished login loses nothing, also with a profile made meanwhile", |lab| {
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.within(LONG, "the logout", |app, _| (app.names().is_empty() && app.account_state().contains("\"gate\":\"start\"")).then_some(()))?;
            // The list comes, the profiles themselves do not.
            way.set(|method, path| if method == "GET" && path.contains("/records/") { Fate::Broken } else { Fate::Pass });
            lab.click(&login(&password))?;
            lab.holds("A.gate === 'pull' && !$('a-skip').hidden")?;
            lab.click("$('a-skip').click()")?;
            lab.shows("[A.gate, $('adlg').hidden].join()", ",true")?;
            lab.say("newprofile:work\tnone\t\t\t\t")?;
            lab.say(&format!("go:{}/in?again", lab.site.base()))?;
            lab.asked("/in?again", &[], 0)?;
            lab.settled("work")?;
            way.mend();
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.within(LONG, "both", |app, _| (app.account.idle() && app.account.files.unsaved().iter().all(|n| app.live.contains_key(n))).then_some(()))?;
            ensure(lab.app.names().len() == 2, &format!("{:?}", lab.app.names()))?;
            lab.click("acctClose()")
        })?;
        self.check("a server that takes a request and says nothing does not hold the logout screen for ever", |lab| {
            way.set(|_, _| Fate::Silent);
            let from = Instant::now();
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.within(Duration::from_secs(100), "an answer", |app, _| app.account.idle().then_some(()))?;
            lab.holds("A.gate === 'leave' && !$('a-leave-ask').hidden")?;
            println!("    (asked after {} s of silence)", from.elapsed().as_secs());
            way.mend();
            lab.click("$('a-stay-go').click()")?;
            lab.shows("[A.gate, S.all.length].join()", ",2")
        })
    }
}
