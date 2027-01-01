//! `wisp --apptest upgrade`: the profiles of a wisp from before accounts (released 0.3.2) through the
//! making of an account, with a server that fails at every step of it. Needs the account server on this
//! computer (`WISP_ACCOUNT_API`) and no internet.

use super::*;
use crate::network::{self, Proxy};
use std::path::{Path, PathBuf};

const LONG: Duration = Duration::from_secs(60);
/// All that 0.3.2 wrote in a profile's folder. Its proxy password is in the Keychain, under `store_id`.
#[cfg(target_os = "macos")]
const OLD: [&str; 7] = ["store_id", "network", "last_url", "zoom", "fp_seed", "pinned", "lite"];
/// Windows had no release without accounts after 0.4.0: that one keeps the proxy password in the folder,
/// and says there where the logins are.
#[cfg(windows)]
const OLD: [&str; 11] = ["store_id", "network", "network.secret", "proxy_lock", "webview2_data", "last_url", "zoom", "fp_seed", "pinned", "lite", "ads_on"];

/// What becomes of one request.
#[derive(Clone, Copy)]
pub(super) enum Fate {
    Pass,
    /// The server answers that it cannot.
    Broken,
    /// It never arrives.
    Unheard,
    /// The server does it, and the answer gets lost.
    AnswerLost,
    /// It arrives, and nothing is ever said.
    Silent,
}

type Rule = Box<dyn FnMut(&str, &str) -> Fate + Send>;

/// The way to the account server, which fails as told.
pub(super) struct Way {
    pub(super) api: String,
    rule: Arc<Mutex<Rule>>,
}

impl Way {
    pub(super) fn start(server: &str) -> std::io::Result<Way> {
        let (at, path) = server.trim_start_matches("http://").split_once('/').unwrap_or_default();
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let way = Way { api: format!("http://{}/{path}", listener.local_addr()?), rule: Arc::new(Mutex::new(Box::new(|_, _| Fate::Pass))) };
        let (at, rule) = (at.to_string(), way.rule.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (at, rule) = (at.clone(), rule.clone());
                thread::spawn(move || carry(stream, &at, &rule));
            }
        });
        Ok(way)
    }

    pub(super) fn set(&self, rule: impl FnMut(&str, &str) -> Fate + Send + 'static) {
        *self.rule.lock().unwrap() = Box::new(rule);
    }

    pub(super) fn mend(&self) {
        self.set(|_, _| Fate::Pass);
    }
}

/// One request and its answer: wisp asks for a connection of its own each time, closed after.
fn carry(mut client: TcpStream, at: &str, rule: &Mutex<Rule>) -> Option<()> {
    let (mut got, mut buf) = (Vec::new(), [0u8; 64 * 1024]);
    loop {
        if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&got[..end]).to_ascii_lowercase();
            let body: usize = head.lines().find_map(|l| l.strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
            if got.len() >= end + 4 + body {
                break;
            }
        }
        match client.read(&mut buf).ok()? {
            0 => return None,
            n => got.extend_from_slice(&buf[..n]),
        }
    }
    let first = String::from_utf8_lossy(got.split(|b| *b == b'\r').next()?).into_owned();
    let mut words = first.split(' ');
    let fate = (rule.lock().unwrap())(words.next()?, words.next()?);
    match fate {
        Fate::Unheard => None,
        Fate::Silent => {
            thread::sleep(Duration::from_secs(120));
            None
        }
        Fate::Broken => client.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok(),
        Fate::Pass | Fate::AnswerLost => {
            let mut server = TcpStream::connect(at).ok()?;
            server.write_all(&got).ok()?;
            let mut answer = Vec::new();
            server.read_to_end(&mut answer).ok()?;
            match fate {
                Fate::Pass => client.write_all(&answer).ok(),
                _ => None,
            }
        }
    }
}

/// A profile as it was before the update.
#[derive(Debug, PartialEq)]
struct Old {
    name: String,
    store_id: Vec<u8>,
    proxy: Proxy,
    flags: (bool, bool),
    zoom: Option<String>,
}

fn old(root: &Path, name: &str) -> Old {
    let dir = root.join(name);
    Old {
        name: name.to_string(),
        store_id: fs::read(dir.join("store_id")).unwrap_or_default(),
        proxy: network::load(&dir),
        flags: (dir.join("pinned").exists(), dir.join("lite").exists()),
        zoom: fs::read_to_string(dir.join("zoom")).ok(),
    }
}

/// Nothing of the profiles of before is gone or changed. (A proxy password is read from the Keychain.)
fn intact(app: &App, before: &[Old]) -> Check {
    for was in before {
        let now = old(&app.root, &was.name);
        ensure(app.root.join(&was.name).is_dir(), &format!("{} is gone", was.name))?;
        // An empty one gets its store when it is first read.
        ensure(now == *was || (was.store_id.is_empty() && Old { store_id: Vec::new(), ..now } == *was), &format!("{} changed from {was:?}", was.name))?;
    }
    Ok(())
}

impl Lab {
    pub(super) fn upgrade(&mut self) -> Check {
        let server = std::env::var("WISP_ACCOUNT_API").unwrap_or_else(|_| ACCOUNTS.to_string());
        let at = server.trim_start_matches("http://").split('/').next().unwrap_or_default().to_string();
        if !at.starts_with("127.0.0.1:") || TcpStream::connect(&at).is_err() {
            println!("--  not checked: upgrade (needs a server on this computer: site/worker/dev.sh 8801 <new folder>)");
            return Ok(());
        }
        let base = std::env::temp_dir().join(format!("wisp-apptest-{}-upgrade", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let way = Way::start(&server).map_err(|e| e.to_string())?;
        let mut made: Vec<App> = Vec::new();
        let result = self.through_failures(&base, &way, &server, &mut made);
        if result.is_err() {
            eprintln!("account: {}", self.app.account_state());
        }
        self.give_up(&base, made);
        result
    }

    /// Whatever happened, every device gives up its profiles, with the passwords and the site data.
    /// The app this run began with is in front again, and `base` is gone.
    pub(super) fn give_up(&mut self, base: &Path, mut made: Vec<App>) {
        for _ in 0..made.len() + 1 {
            let _ = self.act(|app| {
                app.share_quit();
                app.close_all();
                for name in app.names() {
                    let _ = app.remove(&name);
                }
                app.account.forget_all();
            });
            if let Some(app) = made.pop() {
                made.insert(0, std::mem::replace(&mut self.app, app));
            }
        }
        self.idle(500);
        // The first of them is the one this run began with.
        if let Some(first) = made.iter().position(|app| !app.root.starts_with(base)) {
            self.app = made.swap_remove(first);
        }
        drop(made);
        let _ = fs::remove_dir_all(base);
    }

    /// The app on `root` is in front from here on, started as the real one starts. The one before is kept.
    pub(super) fn start_on(&mut self, root: &Path, api: &str, made: &mut Vec<App>) -> Check {
        let app = self.device(root, api)?;
        made.push(std::mem::replace(&mut self.app, app));
        self.shows("typeof acct", "function")?;
        self.act(App::account_start)?;
        self.act(|app| app.sync(""))?;
        self.act(|app| if app.may_use() { app.restore().map_err(|e| e.to_string()) } else { Ok(()) })?
    }

    /// Profiles as 0.3.2 leaves them in `root`: made by this app without an account, then everything
    /// it writes that 0.3.2 did not is taken away again.
    fn as_before(&mut self, root: &Path, proxies: &[(&str, Kind, u16)], made: &mut Vec<App>) -> Result<Vec<Old>, String> {
        let app = self.device(root, "http://127.0.0.1:9/api/account")?;
        made.push(std::mem::replace(&mut self.app, app));
        self.app.account.free = true;
        self.shows("typeof acct", "function")?;
        let mut names = Vec::new();
        for name in ["work", "one", "two", "three", "four"] {
            self.say(&format!("newprofile:{name}\tnone\t\t\t\t"))?;
            self.say(&format!("go:{}/in?{name}", self.site.base()))?;
            self.asked(&format!("/in?{name}"), &[], 0)?;
            self.settled(name)?;
            names.push(name.to_string());
        }
        for &(name, kind, port) in proxies {
            self.say(&format!("newprofile:{name}\t{}\t127.0.0.1\t{port}\talice\ts3cret", kind.word()))?;
            self.say(&format!("go:http://{FAR}/in?{name}"))?;
            self.asked(&format!("/in?{name}"), &[], 0)?;
            self.settled(name)?;
            names.push(name.to_string());
        }
        self.idle(1000);
        self.act(App::close_all)?;
        fs::create_dir_all(root.join("empty")).map_err(|e| e.to_string())?;
        names.push("empty".to_string());
        for (file, text) in [("work/pinned", ""), ("one/lite", ""), ("two/zoom", "1.3")] {
            fs::write(root.join(file), text).map_err(|e| e.to_string())?;
        }
        for name in &names {
            for entry in fs::read_dir(root.join(name)).map_err(|e| e.to_string())?.flatten() {
                let kept = entry.file_name().to_str().is_some_and(|n| OLD.contains(&n));
                if !kept && entry.file_type().is_ok_and(|t| t.is_file()) {
                    fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
                }
            }
        }
        let _ = fs::remove_dir_all(root.join(crate::sync::DIR));
        fs::write(root.join(".awake"), "work").map_err(|e| e.to_string())?;
        Ok(names.iter().map(|name| old(root, name)).collect())
    }

    /// Every one opens signed in, and the proxied ones through their proxies.
    fn all_sign_in(&mut self, before: &[Old], proxies: &[(&str, &relay::Upstream)]) -> Check {
        for was in before.iter().filter(|was| was.name != "empty") {
            let name = was.name.clone();
            let mock = proxies.iter().find(|(n, _)| *n == name).map(|(_, mock)| *mock);
            let (from, asked) = (self.site.seen().len(), mock.map_or(0, |m| m.asked().len()));
            self.say(&format!("close:{name}"))?;
            self.say(&format!("open:{name}"))?;
            self.asked("/in", &["sid=secret1", "seen=1"], from).map_err(|e| format!("{name}: {e}"))?;
            self.asked("/saw?store=kept", &["sid=secret1"], from).map_err(|e| format!("{name}: {e}"))?;
            if let Some(mock) = mock {
                ensure(mock.asked()[asked..].iter().any(|a| a.contains(FAR)), &format!("{name} did not go through its proxy"))?;
            }
            self.settled(&name)?;
            self.say(&format!("close:{name}"))?;
        }
        Ok(())
    }

    pub(super) fn make(&mut self, user: &str, password: &str) -> Check {
        self.click(&format!("$('a-which-make').click(); $('a-new-user').value='{user}'; $('a-new-pass').value=$('a-new-pass2').value='{password}'; $('a-make-go').click()"))
    }

    fn through_failures(&mut self, base: &Path, way: &Way, server: &str, made: &mut Vec<App>) -> Check {
        let hex = |n: usize| crate::account::random::<16>().iter().map(|b| format!("{b:02x}")).collect::<String>()[..n].to_string();
        let (user, password) = (format!("u{}", hex(12)), hex(20));
        let socks = relay::upstream(Kind::Socks5, self.site.port, "alice", "s3cret");
        let http = relay::upstream(Kind::Http, self.site.port, "alice", "s3cret");
        let root: PathBuf = base.join("old");
        let proxies = [("far", Kind::Socks5, socks.port), ("web", Kind::Http, http.port)];
        let mocks = [("far", &socks), ("web", &http)];
        let mut before = Vec::new();

        self.check("profiles as 0.3.2 left them are all there, and nothing opens before there is an account", |lab| {
            before = lab.as_before(&root, &proxies, made)?;
            ensure(before.iter().filter(|p| p.proxy.is_on() && p.proxy.pass == "s3cret").count() == 2, "the proxies are not set up")?;
            lab.start_on(&root, &way.api, made)?;
            lab.shows("[A.gate, A.view, S.all.length].join()", "start,make,8")?;
            ensure(lab.app.live.is_empty(), "a profile opened without an account")?;
            intact(&lab.app, &before)
        })?;
        for (what, fate) in [("cannot be reached", Fate::Unheard), ("answers with an error", Fate::Broken)] {
            self.check(&format!("a server that {what} while the account is made changes nothing"), |lab| {
                way.set(move |_, path| if path.ends_with("/new") { fate } else { Fate::Pass });
                lab.make(&user, &password)?;
                lab.holds("!A.s.busy && $('a-err').textContent !== ''")?;
                lab.shows("A.gate", "start")?;
                intact(&lab.app, &before)
            })?;
        }
        let mut code = String::new();
        self.check("an account whose answer got lost is logged in to after a restart, and its recovery code is still shown", |lab| {
            way.set(|_, path| if path.ends_with("/new") { Fate::AnswerLost } else { Fate::Pass });
            lab.make(&user, &password)?;
            lab.holds("!A.s.busy && $('a-err').textContent !== ''")?;
            intact(&lab.app, &before)?;
            way.mend();
            lab.start_on(&root, &way.api, made)?;
            lab.shows("A.gate", "start")?;
            // From here on the server takes two profiles and no more.
            let mut room = 2;
            way.set(move |method, _| {
                if method != "PUT" {
                    return Fate::Pass;
                }
                room -= 1;
                if room >= 0 { Fate::Pass } else { Fate::Broken }
            });
            lab.click(&format!("$('a-which-login').click(); $('a-user').value='{user}'; $('a-pass').value='{password}'; $('a-login-go').click()"))?;
            lab.within(LONG, "the recovery code", |app, _| app.account_state().contains("\"gate\":\"code\"").then_some(()))?;
            code = lab.js("return $('a-code').textContent")?;
            ensure(crate::account::recovery_read(&code).is_some(), "that is no recovery code")?;
            intact(&lab.app, &before)
        })?;
        self.check("a backup that fails partway keeps every profile, its logins and its proxy, and they open", |lab| {
            lab.click("$('a-saved').click(); $('a-code-go').click()")?;
            lab.shows("A.gate", "")?;
            lab.within(LONG, "the backup to fail", |app, _| app.account_state().contains("\"syncing\":false").then_some(()))?;
            lab.holds("A.s.problem !== ''")?;
            let unsaved = lab.app.account.files.unsaved();
            ensure(unsaved.len() >= 6, &format!("too much counts as saved: {unsaved:?}"))?;
            intact(&lab.app, &before)?;
            lab.all_sign_in(&before, &mocks)
        })?;
        self.check("logging out then names what is only here, and removes nothing", |lab| {
            way.set(|_, _| Fate::Unheard);
            lab.click("$('o-acct').click(); $('a-to-logout').click(); $('a-logout-go').click()")?;
            lab.holds("A.gate === 'leave' && !$('a-leave-ask').hidden && ['work', 'far', 'web', 'empty'].every(n => $('a-leave-names').textContent.includes(n))")?;
            lab.click("$('a-stay-go').click()")?;
            lab.shows("A.gate", "")?;
            intact(&lab.app, &before)
        })?;
        for (what, broken, fate) in [("list", "GET", Fate::Unheard), ("state", "/state", Fate::Broken), ("answers", "PUT", Fate::AnswerLost)] {
            self.check(&format!("a backup with the {what} lost keeps every profile"), |lab| {
                way.set(move |method, path| if method == broken || path.ends_with(broken) { fate } else { Fate::Pass });
                lab.act(App::close_all)?;
                lab.click("$('o-acct').click(); $('a-sync').click()")?;
                lab.holds("A.s.problem !== '' && !A.s.syncing")?;
                lab.click("acctClose()")?;
                intact(&lab.app, &before)
            })?;
        }
        self.check("after a restart with the server well again, all of it is backed up, once each", |lab| {
            way.mend();
            lab.start_on(&root, &way.api, made)?;
            lab.shows("A.gate", "")?;
            intact(&lab.app, &before)?;
            lab.act(App::close_all)?;
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.within(LONG, "all to be sent", |app, _| (app.account.idle() && app.account.files.unsaved().is_empty()).then_some(()))?;
            lab.click("acctClose()")?;
            let wire = crate::account::Net(server.to_string());
            let account_root = crate::account::Root::new(&user, &password);
            let ids: Vec<String> = lab.app.account.files.items().into_iter().map(|i| i.id).collect();
            intact(&lab.app, &before)?;
            // Looked at from outside, as another device would, which this one then learns of.
            let there = crate::account::login(&wire, &user, &account_root, "Elsewhere").map_err(|e| e.text())?;
            let session = crate::account::Session { wire: &wire, user: &user, token: &there.session };
            let records = session.records().map_err(|e| e.text())?;
            let alive = records.iter().filter(|r| !r.gone && r.id != crate::account::COMMON).count();
            ensure(alive == before.len() && records.iter().filter(|r| !r.gone).all(|r| ids.contains(&r.id)), &format!("{alive} records for {} profiles", before.len()))
        })?;
        self.check("a bookmark made here is backed up", |lab| {
            // Seen from outside just now, so this one is replaced: it logs in again.
            lab.act(App::sync_look)?;
            lab.holds("A.gate === 'start'")?;
            lab.click(&format!("$('a-which-login').click(); $('a-user').value='{user}'; $('a-pass').value='{password}'; $('a-login-go').click()"))?;
            lab.within(LONG, "the profiles", |app, _| (app.names().len() == before.len() && app.account.idle()).then_some(()))?;
            lab.say("open:work")?;
            lab.settled("work")?;
            lab.click("$('star').click()")?;
            lab.holds("$('star').getAttribute('aria-pressed') === 'true'")?;
            lab.click("$('o-acct').click(); $('a-sync').click()")?;
            lab.within(LONG, "it to be sent", |app, _| (app.account.idle() && app.account.files.unsaved().iter().all(|n| n == "work")).then_some(()))?;
            lab.click("acctClose()")?;
            // The history stays on this computer.
            ensure(!lab.app.history("work").is_empty(), "no history was kept")?;
            let files = &lab.app.account.files;
            let (item, held) = (files.item(Some("work".to_string())), files.held(Some("work")).ok_or("no record")?);
            let data = lab.app.account.secrets.data.ok_or("no key")?;
            let text = crate::account::open_record(&data, &item.id, held.version, &held.sealed).ok_or("it does not open")?;
            let record = crate::share::Shared::from_json(&text).ok_or("no profile in it")?;
            ensure(record.pages == 0, &format!("the record holds {} pages of history", record.pages))
        })?;
        self.check("on another device they all arrive, signed in and with their proxies", |lab| {
            let kept = lab.app.bookmarks();
            ensure(kept.len() == 1, &format!("bookmarks: {kept:?}"))?;
            lab.start_on(&base.join("new"), server, made)?;
            lab.click(&format!("$('a-which-login').click(); $('a-user').value='{user}'; $('a-pass').value='{password}'; $('a-login-go').click()"))?;
            lab.within(LONG, "the profiles", |app, _| (app.names().len() == before.len() && app.account.idle()).then_some(()))?;
            lab.shows("A.gate", "")?;
            // The one that was open is opened here too, and what it loads is this device's own visit: one line.
            ensure(before.iter().all(|p| lab.app.history(&p.name).len() <= usize::from(lab.app.live.contains_key(&p.name))), "history came along")?;
            ensure(lab.app.bookmarks() == kept, &format!("bookmarks: {:?}", lab.app.bookmarks()))?;
            for was in &before {
                let now = old(&lab.app.root, &was.name);
                ensure(now.proxy == was.proxy && now.flags == was.flags && now.zoom == was.zoom, &format!("{}: {now:?}, was {was:?}", was.name))?;
            }
            lab.all_sign_in(&before, &mocks)
        })
    }
}
