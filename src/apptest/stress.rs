//! `wisp --apptest stress`: an account with hundreds of profiles, some near the size limit, in the
//! real app; wisp ended and killed in the middle of backups, and started again. Needs the account
//! server on this computer (`WISP_ACCOUNT_API`) and no internet. `WISP_STRESS_N` sets how many
//! profiles (220).

use super::*;
use crate::{
    account::{self, Net, Root, Session},
    network,
    record::{self, Local, Logins},
    share::{Cookie, Shared},
};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const LONG: Duration = Duration::from_secs(120);
/// Profiles that are changed on this device before wisp is ended.
const AGAIN: [usize; 6] = [0, 1, 2, 3, 4, 5];
/// Those the killed wisp signs in to anew. Others, which this process never opens: WebKit keeps a
/// store's cookies in memory, so here it would not see what another process wrote.
const KILLED: [usize; 6] = [10, 11, 12, 13, 14, 15];

fn many() -> usize {
    std::env::var("WISP_STRESS_N").ok().and_then(|n| n.parse().ok()).filter(|n| *n >= 20).unwrap_or(220)
}

fn name(n: usize) -> String {
    format!("p{n:03}")
}

fn site_of(name: &str) -> String {
    format!("https://{name}.example")
}

fn sid(name: &str, value: &str) -> Cookie {
    Cookie { name: "sid".into(), value: value.into(), domain: format!("{name}.example"), path: "/".into(), expires: 2_000_000_000, secure: true, host_only: true, ..Cookie::default() }
}

fn signed(app: &App, name: &str, value: &str) -> Result<(), String> {
    let view = &app.live.get(name).ok_or_else(|| format!("{name} is not open"))?.view;
    crate::sharing::put_cookies(view, &[sid(name, value)]).map(drop).map_err(|e| e.to_string())
}

/// What the copy of `name` on this device signs in with, and what the sites saved.
fn held(app: &App, name: &str) -> Result<Shared, String> {
    let files = &app.account.files;
    let (item, held) = (files.item(Some(name.to_string())), files.held(Some(name)).ok_or_else(|| format!("{name} has no record"))?);
    let data = app.account.secrets.data.ok_or("no key")?;
    let text = account::open_record(&data, &item.id, held.version, &held.sealed).ok_or_else(|| format!("{name}: its record does not open"))?;
    Shared::from_json(&text).ok_or_else(|| format!("{name}: no profile in its record"))
}

fn value(p: &Shared, name: &str) -> String {
    p.cookies.iter().find(|c| c.name == "sid" && c.domain.ends_with(&format!("{name}.example"))).map(|c| c.value.clone()).unwrap_or_default()
}

fn saved(p: &Shared, origin: &str) -> usize {
    p.storage.iter().find(|(o, _)| o == origin).map_or(0, |(_, items)| items.iter().map(|(k, v)| k.len() + v.len()).sum())
}

/// Every profile has its own, last sign-in.
fn check_all(app: &App, want: &BTreeMap<String, String>) -> Check {
    for (name, sid) in want {
        let got = value(&held(app, name)?, name);
        ensure(got == *sid, &format!("{name} is signed in with {got:?}, not {sid:?}"))?;
    }
    Ok(())
}

impl Lab {
    pub(super) fn stress(&mut self) -> Check {
        let api = std::env::var("WISP_ACCOUNT_API").unwrap_or_else(|_| ACCOUNTS.to_string());
        let at = api.trim_start_matches("http://").split('/').next().unwrap_or_default().to_string();
        ensure(at.starts_with("127.0.0.1:") && TcpStream::connect(&at).is_ok(), "stress needs a server on this computer: site/worker/dev.sh")?;
        let base = std::env::temp_dir().join(format!("wisp-apptest-{}-stress", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let first = self.device(&base.join("first"), &api)?;
        let free = std::mem::replace(&mut self.app, first);
        let mut roots = vec![base.join("first")];
        let result = self.stressed(&base, &api, &mut roots);
        if result.is_err() {
            eprintln!("account: {}", self.app.account_state().chars().take(3000).collect::<String>());
        }
        // Whatever happened, every device gives up its profiles, with the passwords and the site data.
        let _ = std::mem::replace(&mut self.app, free);
        self.other = None;
        for root in roots {
            if let Ok(app) = self.device(&root, "http://127.0.0.1:9/api/account") {
                let free = std::mem::replace(&mut self.app, app);
                let _ = self.shows("typeof acct", "function");
                let _ = self.within(LONG, "the clean-up", |app, _| {
                    app.account_start();
                    app.share_quit();
                    app.close_all();
                    for name in app.names() {
                        let _ = app.remove(&name);
                    }
                    app.account.forget_all();
                    Some(())
                });
                // The stores that a killed run had already set aside.
                #[cfg(target_os = "macos")]
                let _ = self.within(LONG, "the data stores to go", |app, _| {
                    app.forget_stores();
                    app.forget.lock().unwrap().is_empty().then_some(())
                });
                drop(std::mem::replace(&mut self.app, free));
            }
        }
        let _ = fs::remove_dir_all(&base);
        result
    }

    /// wisp ends here and now, whatever it was doing, and is started on the same folder.
    fn restart(&mut self, api: &str) -> Check {
        let root = self.app.root.clone();
        let placeholder = self.device(&root.with_extension("idle"), "http://127.0.0.1:9/api/account")?;
        drop(std::mem::replace(&mut self.app, placeholder));
        let again = self.device(&root, api)?;
        self.app = again;
        self.shows("typeof acct", "function")?;
        self.act(App::account_start)
    }

    fn backed_up(&mut self) -> Check {
        // This may send hundreds of records. The separate quit assertion still checks its 10-second budget.
        self.within(Duration::from_secs(300), "everything to be backed up", |app, _| {
            (app.account.idle() && app.account.files.unsaved().is_empty()).then_some(())
        }).map_err(|why| {
            let left = self.app.account.files.unsaved().len();
            format!("{why} ({left} records left, account idle: {})", self.app.account.idle())
        })
    }

    fn open_up(&mut self, name: &str) -> Check {
        self.say(&format!("open:{name}"))?;
        let name = name.to_string();
        self.within(LONG, &format!("{name} to be open"), move |app, _| (!app.waits(&name) && app.live.get(&name).is_some_and(|p| p.loading.is_none())).then_some(()))?;
        self.idle(150);
        Ok(())
    }

    /// Run `code` in the page of `name`.
    fn page(&mut self, name: &str, code: &str) -> Check {
        let (name, code) = (name.to_string(), code.to_string());
        self.act(move |app| app.live.get(&name).ok_or("not open".to_string())?.view.evaluate_script(&code).map_err(|e| e.to_string()))??;
        self.idle(400);
        Ok(())
    }

    fn visit(&mut self, name: &str, url: &str) -> Check {
        let from = self.site.seen().len();
        self.say(&format!("go:{url}"))?;
        let path = url.rsplit('/').next().unwrap_or_default();
        self.asked(&format!("/{path}"), &[], from)?;
        self.settled(name)
    }

    fn shut_all(&mut self) -> Check {
        self.act(App::close_all)?;
        self.idle(300);
        Ok(())
    }

    fn stressed(&mut self, base: &Path, api: &str, roots: &mut Vec<PathBuf>) -> Check {
        let n = many();
        let hex = |len: usize| account::random::<16>().iter().map(|b| format!("{b:02x}")).collect::<String>()[..len].to_string();
        let (user, password) = (format!("s{}", hex(12)), hex(20));
        let mock = relay::upstream(Kind::Socks5, self.site.port, "alice", "s3cret");
        let proxy = network::Proxy { kind: Kind::Socks5, host: "127.0.0.1".into(), port: mock.port, user: "alice".into(), pass: "s3cret".into() };
        let proxied = |name: &str| name.strip_prefix('p').and_then(|n| n.parse::<usize>().ok()).is_some_and(|i| i % 40 == 20);
        let stay = self.site.base();
        // What every profile is signed in with, as it should be.
        let mut want: BTreeMap<String, String> = (0..n).map(|i| (name(i), format!("v{i}"))).collect();
        want.insert("big".into(), "vbig".into());
        const BIG: usize = 1_900_000;

        // Another device made them: the account has them before this one logs in.
        let start = Instant::now();
        {
            let wire = Net(api.to_string());
            let (root, data) = (Root::new(&user, &password), account::random());
            let token = account::create(&wire, &account::New { user: &user, root: &root, data: &data, recovery: &account::random(), device: "Seed" }).map_err(|e| e.text())?;
            let session = Session { wire: &wire, user: &user, token: &token };
            for (name, value) in &want {
                let id = hex(32);
                let through = if proxied(name) { proxy.clone() } else { network::Proxy::default() };
                let url = if through.is_on() { format!("http://{FAR}/stay?{name}") } else { format!("{stay}/stay?{name}") };
                let storage = if name == "big" {
                    (0..3).map(|k| (site_of(&format!("big{k}")), vec![("k".to_string(), noise(BIG))])).collect()
                } else {
                    vec![(site_of(name), vec![("k".to_string(), value.clone())])]
                };
                let local = Local { name: name.clone(), locked: through.is_on(), proxy: Some(through), seed: account::random(), last_url: Some(url), ..Local::default() };
                let logins = Logins { cookies: vec![sid(name, value)], storage, ..Logins::default() };
                let text = record::merge(None, &local, Some(&logins)).ok_or("no record")?;
                session.put(&id, 1, &account::seal_record(&data, &id, 1, &text)).map_err(|e| e.text())?;
            }
        }
        println!("    {} records put on the server in {:.1} s", want.len(), start.elapsed().as_secs_f32());

        let all = want.len();
        let start = Instant::now();
        self.shows("[A.gate, A.view].join()", "start,make")?;
        self.click(&format!("$('a-which-login').click(); $('a-user').value='{user}'; $('a-pass').value='{password}'; $('a-login-go').click()"))?;
        self.within(LONG, "all profiles to arrive", |app, _| (app.names().len() == all && app.account.idle()).then_some(()))?;
        println!("ok  {all} profiles arrive at a login ({:.1} s)", start.elapsed().as_secs_f32());
        ensure(self.app.names() == want.keys().cloned().collect::<Vec<_>>(), "other names than were put there")?;
        check_all(&self.app, &want)?;
        for name in want.keys() {
            let dir = self.app.root.join(name);
            ensure(network::locked(&dir) == proxied(name), &format!("{name}: its lock is wrong"))?;
        }
        ensure(self.app.live.is_empty(), "a profile opened by itself")?;

        // Some are used here, the big one and a proxied one among them.
        let used: Vec<String> = AGAIN.iter().map(|i| name(*i)).chain([name(20), "big".into()]).collect();
        let start = Instant::now();
        for who in &used {
            let before = mock.asked().len();
            self.open_up(who)?;
            ensure(mock.asked()[before..].iter().any(|a| a.contains(FAR)) == (*who == name(20)), &format!("{who} took the wrong way"))?;
            self.shut_all()?;
        }
        println!("ok  {} of them open with their logins, the proxied one through its proxy ({:.1} s)", used.len(), start.elapsed().as_secs_f32());

        // wisp ends in the middle of a backup of everything.
        for who in AGAIN.map(name) {
            self.open_up(&who)?;
            want.insert(who.clone(), format!("new-{who}"));
            let value = want[&who].clone();
            self.act(move |app| signed(app, &who, &value))??;
        }
        self.idle(500);
        let names: Vec<String> = want.keys().cloned().collect();
        let pins = names.clone();
        self.within(LONG, "every profile to be changed", move |app, _| Some(pins.iter().try_for_each(|who| app.mark(who, App::PINNED, true).map_err(|e| e.to_string()))))??;
        self.act(|app| {
            app.save_awake();
            app.account_quit()
        })?;
        let start = Instant::now();
        let third = all / 3;
        self.within(LONG, "a third to be sent", move |app, _| (app.account.files.unsaved().len() <= all - third).then_some(()))?;
        let left = self.app.account.files.unsaved().len();
        ensure(left > 0, "it was over before wisp could be ended")?;
        println!("    ended {:.1} s into the backup, {left} of {all} not yet sent", start.elapsed().as_secs_f32());
        self.restart(api)?;
        ensure(self.app.names() == names, "a profile is gone after the restart")?;
        let start = Instant::now();
        self.click("$('o-acct').click(); $('a-sync').click()")?;
        self.backed_up()?;
        ensure(self.app.account.files.unsaved().is_empty(), "not all was sent")?;
        ensure(self.app.names() == names, "a profile is doubled or gone")?;
        check_all(&self.app, &want)?;
        ensure(held(&self.app, &name(20))?.proxy == proxy, "the proxy is not in the account's copy")?;
        println!("ok  wisp ended in the middle of a backup: the next one sends the rest ({:.1} s)", start.elapsed().as_secs_f32());

        // A quit, with its ten seconds, after everything changed.
        let pins = names.clone();
        self.within(LONG, "every profile to be changed", move |app, _| Some(pins.iter().try_for_each(|who| app.mark(who, App::PINNED, false).map_err(|e| e.to_string()))))??;
        let start = Instant::now();
        let done = self.act(|app| app.account_quit())?;
        ensure(!done, "it did not wait for the changes")?;
        self.within(LONG, "wisp to end", |app, _| app.account.quit_now(app.sharing.moves()).then_some(()))?;
        let (took, left) = (start.elapsed().as_secs_f32(), self.app.account.files.unsaved().len());
        ensure(took < 12.0, &format!("the quit took {took:.1} s"))?;
        println!("ok  a quit with {all} changed profiles takes {took:.1} s and leaves {left} for later");
        self.restart(api)?;
        self.click("$('o-acct').click(); $('a-sync').click()")?;
        self.backed_up()?;

        // A site that left no cookie, visited before wisp ended, with what it saved.
        let who = name(8);
        let local = format!("http://localhost:{}", self.site.port);
        self.open_up(&who)?;
        self.visit(&who, &format!("{local}/stay?here"))?;
        self.page(&who, "localStorage.setItem('only','here')")?;
        self.visit(&who, &format!("{stay}/stay?away"))?;
        self.shut_all()?;
        self.restart(api)?;
        self.click("$('o-acct').click(); $('a-sync').click()")?;
        self.backed_up()?;
        ensure(saved(&held(&self.app, &who)?, &local) > 0, "what a site saved is not in the backup made after a restart")?;
        println!("ok  what a site saved is backed up also after wisp was started again");

        // Killed outright, at different moments of a backup.
        let root = self.app.root.clone();
        let placeholder = self.device(&root.with_extension("idle"), "http://127.0.0.1:9/api/account")?;
        drop(std::mem::replace(&mut self.app, placeholder));
        for (round, after) in [0u64, 300, 1000, 2500].into_iter().enumerate() {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let mut child = Command::new(exe).args(["--apptest", "stress-kill"]).arg(&root).arg(round.to_string()).env("WISP_ACCOUNT_API", api).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            let mut lines = BufReader::new(child.stdout.take().ok_or("no pipe")?).lines();
            let mut left = None;
            for line in lines.by_ref().map_while(Result::ok) {
                if let Some(said) = line.strip_prefix("backing ") {
                    left = Some(said.to_string());
                    break;
                }
                println!("    child: {line}");
            }
            thread::sleep(Duration::from_millis(after));
            let _ = child.kill();
            let _ = child.wait();
            let left = left.ok_or("the child did not get to its backup")?;
            for who in KILLED.map(name) {
                want.insert(who.clone(), format!("kill{round}-{who}"));
            }
            println!("    killed (pid {}) {after} ms into a backup of {left} changes", child.id());
        }
        let again = self.device(&root, api)?;
        self.app = again;
        self.shows("typeof acct", "function")?;
        self.act(App::account_start)?;
        ensure(self.app.names() == names, "a profile is gone or doubled after being killed")?;
        self.click("$('o-acct').click(); $('a-sync').click()")?;
        self.backed_up()?;
        ensure(self.app.names() == names, "a profile is gone or doubled")?;
        check_all(&self.app, &want)?;
        ensure(saved(&held(&self.app, "big")?, &site_of("big2")) == BIG + 1, "the big one lost what a site saved")?;
        println!("ok  killed four times in the middle of a backup: every last sign-in is there, once");

        // One grows over the limit.
        const NOISE: &str = "localStorage.setItem('k',Array.from({length:3500000},()=>String.fromCharCode(0x21+Math.random()*222|0)).join(''))";
        let who = name(9);
        self.open_up(&who)?;
        self.visit(&who, &format!("{local}/stay?big"))?;
        self.page(&who, NOISE)?;
        self.visit(&who, &format!("{stay}/stay?big2"))?;
        self.page(&who, NOISE)?;
        self.shut_all()?;
        let start = Instant::now();
        self.click("$('o-acct').click(); $('a-sync').click()")?;
        self.within(LONG, "the backup", |app, _| (app.account.idle() && app.account_state().contains("over 6 MB")).then_some(()))?;
        ensure(self.app.account.files.unsaved() == [who.clone()], &format!("not only it is unsaved: {:?}", self.app.account.files.unsaved()))?;
        println!("ok  a profile over 6 MB is named and counts as not saved ({:.1} s)", start.elapsed().as_secs_f32());

        // Another device takes over: nothing is on both but what is named, nothing is gone.
        roots.push(base.join("second"));
        let second = self.device(&base.join("second"), api)?;
        self.other = Some(std::mem::replace(&mut self.app, second));
        self.shows("[A.gate, A.view].join()", "start,make")?;
        let start = Instant::now();
        self.click(&format!("$('a-which-login').click(); $('a-user').value='{user}'; $('a-pass').value='{password}'; $('a-login-go').click()"))?;
        self.within(LONG, "all profiles to arrive", |app, _| (app.names().len() == all && app.account.idle()).then_some(()))?;
        check_all(&self.app, &want)?;
        ensure(self.app.names() == names, "other profiles on the new device")?;
        self.swap();
        self.act(App::sync_look)?;
        self.within(LONG, "the old device to be emptied", |app, _| (app.account.idle() && app.names().len() == 1).then_some(()))?;
        ensure(self.app.names() == [who.clone()], &format!("left on the old device: {:?}", self.app.names()))?;
        println!("ok  taken over: the new device has all {all}, the old one keeps only the one that was too big ({:.1} s)", start.elapsed().as_secs_f32());
        self.swap();
        Ok(())
    }
}

/// The wisp that gets killed: it changes every profile, starts a backup, says so, and runs until
/// the test ends it.
pub fn child(root: &Path, round: usize) -> Check {
    let api = std::env::var("WISP_ACCOUNT_API").map_err(|_| "no server")?;
    ensure(api.starts_with("http://127.0.0.1:") && root.starts_with(std::env::temp_dir()), "only for the stress test")?;
    let site = Site::start().map_err(|e| e.to_string())?;
    crate::stores::track();
    let el = EventLoopBuilder::<Msg>::with_user_event().build();
    let window = WindowBuilder::new().with_title("wisp app test, to be killed").build(&el).map_err(|e| e.to_string())?;
    let mut app = App::new(Host::new(window), el.create_proxy(), root.to_path_buf()).map_err(|e| e.to_string())?;
    app.account.api = Some(api);
    app.floor_mb = 0;
    let mut lab = Lab { el, app, site, asked: 1, other: None };
    lab.shows("typeof acct", "function")?;
    lab.act(App::account_start)?;
    lab.within(LONG, "the look at the start", |app, _| app.account.idle().then_some(()))?;
    for who in KILLED.map(name) {
        lab.open_up(&who)?;
        let value = format!("kill{round}-{who}");
        lab.act(move |app| signed(app, &who, &value))??;
    }
    lab.idle(1500);
    let names = lab.app.names();
    let on = round % 2 == 0;
    lab.within(LONG, "every profile to be changed", move |app, _| Some(names.iter().try_for_each(|who| app.mark(who, App::PINNED, on).map_err(|e| e.to_string()))))??;
    let changed = lab.app.account.files.unsaved().len();
    lab.say("acct_sync:")?;
    println!("backing {changed}");
    lab.idle(60_000);
    Err("nobody ended it".to_string())
}

/// `n` letters that packing takes only a quarter off.
fn noise(n: usize) -> String {
    let mut x = u64::from_le_bytes(account::random());
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            char::from(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+-"[(x >> 32) as usize & 63])
        })
        .collect()
}
