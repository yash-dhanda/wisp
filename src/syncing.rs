//! The account on this device, the app's side of `sync.rs`: who is logged in, when a sync runs, what
//! the sidebar shows of it, and putting a profile that came from another device into its web view when
//! it is first opened.
//!
//! Everything that waits (the server, the password's 600,000 rounds) happens on threads. What they need
//! from the app comes back as `Msg::Account`, with the turn they belong to: after a login or a logout
//! the ones before are not listened to any more.
//!
//! **Nothing here opens a page unless `may_use`**, and only `App::account_empty` removes profiles.

use super::{App, Msg, Res};
use crate::{
    account::{self, Fault, Key, Net, Other, Recovery, Root, Session},
    json,
    network,
    record::{self, Logins},
    share::Shared,
    sharing::{self, Then, put_cookies},
    sync::{About, Desk, End, Files, Goal, Held, Item, Now, Place, SHARED, Sync, Trouble},
    userscripts::js_string,
    vault::{Draft, Secrets, Vault},
};
use std::{
    collections::HashSet,
    fs, io,
    path::Path,
    sync::mpsc::{self, Sender},
    time::{Duration, Instant},
};
use tao::event_loop::EventLoopProxy;

/// Something a thread needs done by the app. The result says whether the sidebar must be told all.
pub type Work = Box<dyn FnOnce(&mut App) -> Res<bool> + Send>;

/// How long wisp stays, out of sight, to send the last changes when the user quits.
const QUIT: Duration = Duration::from_secs(10);
/// How long a sync waits for its turn to read a profile while the user has something else moved.
const READ: Duration = Duration::from_secs(120);
/// No sync is waited for: far enough not to wake the app for it.
const NEVER: Duration = Duration::from_secs(3600);
const BUSY: &str = "wisp is still busy with another profile. Try again in a moment.";

/// How long before the first download is tried again, after this many failures in a row. Nothing else
/// is tried again by itself.
fn pause(fails: u32) -> Duration {
    match fails {
        0 | 1 => Duration::from_secs(5),
        n => Duration::from_secs(30 << (n - 2).min(4)).min(Duration::from_secs(300)),
    }
}

/// Logging out.
#[derive(Clone, Debug, Default, PartialEq)]
enum Leave {
    #[default]
    No,
    /// Everything is being sent.
    Syncing,
    /// These have something that is not on the server, and why.
    Asking(Vec<String>, String),
}

/// A profile to open once the one before has its logins: name, whether to show it, and where.
type Wish = (String, bool, Option<String>);

pub struct Syncing {
    pub files: Files,
    pub(crate) vault: Vault,
    pub(crate) secrets: Secrets,
    /// The secrets are there and could not be read yet.
    unread: bool,
    about: About,
    /// The server. None: there is none for this folder (`Syncing::new`).
    pub api: Option<String>,
    /// The bench and the tests of other things use wisp without an account.
    pub free: bool,
    /// Work of another turn is dropped.
    pub turn: u64,
    running: Option<Goal>,
    next: Option<Goal>,
    fails: u32,
    /// When to ask the server: once at the start, and again while the first download is not done.
    look_at: Option<Instant>,
    /// Changed since a sync read them.
    touched: HashSet<String>,
    /// The server does not know this device any more.
    logged_out: bool,
    /// Use wisp although what the account has could not be fetched yet.
    skip: bool,
    leave: Leave,
    wish: Option<Wish>,
    /// The user quit: until when the last changes may still be sent.
    quit: Option<Instant>,
    busy: &'static str,
    /// Why what the user just asked for did not work.
    error: String,
    /// Why the last sync did not work.
    problem: String,
    troubles: Vec<Trouble>,
    /// Said once on the first screen.
    note: String,
    step: (&'static str, usize, usize),
}

impl Syncing {
    pub fn new(root: &Path) -> Syncing {
        let files = Files::new(root);
        // Only the real profiles have the real server. Tests name one of their own.
        let api = (root == super::data_root()).then(|| account::API.to_string());
        #[cfg(any(test, debug_assertions))]
        let api = std::env::var("WISP_ACCOUNT_API").ok().or(api);
        Syncing {
            vault: Vault::new(&root.join(crate::sync::DIR)),
            files,
            secrets: Secrets::default(),
            unread: false,
            about: About::default(),
            api,
            free: false,
            turn: u64::from_ne_bytes(account::random()) >> 1,
            running: None,
            next: None,
            fails: 0,
            look_at: None,
            touched: HashSet::new(),
            logged_out: false,
            skip: false,
            leave: Leave::No,
            wish: None,
            quit: None,
            busy: "",
            error: String::new(),
            problem: String::new(),
            troubles: Vec::new(),
            note: String::new(),
            step: ("", 0, 0),
        }
    }

    pub fn gate_is(&self, gate: &str) -> bool {
        self.gate() == gate
    }

    fn logged_in(&self) -> bool {
        self.about.place == Place::Here
    }

    /// What stands between the user and the profiles. Empty: nothing.
    fn gate(&self) -> &'static str {
        if self.free {
            return "";
        }
        match self.about.place {
            Place::Out | Place::Moved => "start",
            Place::Leaving => "wait",
            _ if self.leave != Leave::No => "leave",
            _ if self.secrets.recovery.is_some() => "code",
            _ if self.skip => "",
            Place::Here if self.about.first => "pull",
            Place::Here => "",
        }
    }

    /// When `account_tick` must run.
    fn due(&self, now: Instant) -> Instant {
        let never = now + NEVER;
        let next = if self.free || !self.logged_in() || self.logged_out || self.running.is_some() { None } else { self.look_at };
        let next = next.unwrap_or(never);
        next.min(self.quit.unwrap_or(never))
    }

    /// The user quit and nothing more is sent.
    pub fn quit_now(&self, moving: bool) -> bool {
        self.quit.is_some_and(|end| sharing::may_quit(Instant::now() >= end, self.running.is_none() && self.next.is_none(), moving))
    }

    /// What changed and is only on this device: named, as far as it has a name. One that is only open
    /// is not listed: whether anything changed in it is seen at the next backup.
    fn unbacked(&self) -> Vec<String> {
        let mut all: Vec<String> = self.files.items().into_iter().filter(|i| i.changed() || i.big).map(|i| i.title()).collect();
        if !self.files.removed().is_empty() {
            all.push("Deleted profiles".to_string());
        }
        all
    }

    /// What logging out now would lose, by name.
    fn left_behind(&self) -> Vec<String> {
        let mut names = self.files.unsaved();
        // The server does not know this device any more, or did not say: the account may be deleted, so what was once
        // backed up may be nowhere but here.
        if self.logged_out || self.fails > 0 {
            names.extend(self.files.names());
        }
        names.extend(self.troubles.iter().map(|t| t.name.clone()).filter(|n| !n.is_empty()));
        names.sort();
        names.dedup();
        if !self.files.removed().is_empty() {
            names.push("Deleted profiles".to_string());
        }
        names
    }

    /// The secrets, if they can be read by now.
    fn read_secrets(&mut self) {
        match self.vault.load() {
            Ok(secrets) => {
                self.secrets = secrets;
                self.unread = false;
            }
            Err(e) => {
                self.unread = true;
                self.problem = format!("wisp cannot read this device's login now: {e}");
            }
        }
    }

    /// Keep the secrets and what is known of the account. What cannot be written is still used until
    /// wisp ends; then the user logs in again.
    fn keep(&mut self) {
        let kept = self.vault.save(&self.secrets).and_then(|()| self.files.set_about(&self.about));
        if let Err(e) = kept {
            self.problem = format!("wisp could not keep your login on this device: {e}");
        }
    }

    /// What was asked before counts no more.
    fn next_turn(&mut self) {
        self.turn += 1;
        (self.running, self.next, self.look_at, self.wish) = (None, None, None, None);
        (self.fails, self.logged_out, self.skip) = (0, false, false);
        (self.busy, self.step) = ("", ("", 0, 0)); // its answer is not listened to any more
        self.touched.clear();
    }

    /// Before another key can take the place of the one on this device.
    fn key_ready(&mut self) -> Res {
        if self.unread {
            self.read_secrets();
        }
        self.key_needed()
    }

    /// Logins that wait for a first opening, and bookmarks that were not saved, open only with the key
    /// they came with.
    fn key_needed(&self) -> Res {
        let needs = |i: &Item| i.waits || (i.name.is_none() && i.unsaved());
        let names: Vec<String> = if self.unread { self.files.items().into_iter().filter(needs).map(Item::title).collect() } else { Vec::new() };
        if names.is_empty() {
            return Ok(());
        }
        Err(format!("wisp cannot read the key on this device now, and without it these would be lost: {}. Unlock your computer's password store and try again.", names.join(", ")).into())
    }

    /// Everything here is locked with `data` from now on.
    fn lock_with(&mut self, data: Key) -> io::Result<()> {
        self.finish_lock()?; // one that was cut short: there is room for one key from before
        if self.secrets.data == Some(data) {
            return Ok(());
        }
        // Without a key from before, it is this one, or what is locked cannot be opened anyway.
        let next = Secrets { old: Some(self.secrets.data.unwrap_or(data)), data: Some(data), ..self.secrets.clone() };
        self.vault.save(&next)?; // both, so that this can go on after it was cut short
        self.secrets = next;
        self.finish_lock()
    }

    fn finish_lock(&mut self) -> io::Result<()> {
        if let (Some(old), Some(data)) = (self.secrets.old, self.secrets.data) {
            self.files.move_over(&old, &data)?;
            self.secrets.old = None;
            self.vault.save(&self.secrets)?;
        }
        Ok(())
    }

    /// For the app test: nothing runs or waits to be sent.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn idle(&self) -> bool {
        self.running.is_none() && self.next.is_none() && self.about.synced > 0 && !self.about.first
    }

    /// For the app test: bookmarks that the server does not have, as after a login to another account.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn bookmarks_unsaved(&mut self) -> Res {
        let text = r#"{"wisp":"1","bookmarks":[["https://a.example","A"]]}"#;
        let data = self.secrets.data.ok_or("no key")?;
        let sealed = account::seal_record(&data, account::COMMON, 0, text);
        Ok(self.files.took(account::COMMON, &Held { version: 0, mark: "none".into(), waits: false, used: false, sealed })?)
    }

    /// For the app test: no secret of it stays on this computer.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn forget_all(&mut self) {
        self.turn += 1;
        self.vault.clear();
    }

}

/// The app as a sync sees it, from the sync's thread.
struct Hand {
    tx: EventLoopProxy<Msg>,
    turn: u64,
}

/// What became of the wish to read a profile.
pub enum Read {
    Now(Box<Now>),
    /// Ask again: the porter is needed elsewhere.
    Busy,
    /// It cannot be read, or is gone.
    Failed,
}

impl Hand {
    fn tell(&self, work: impl FnOnce(&mut App) -> Res<bool> + Send + 'static) {
        let _ = self.tx.send_event(Msg::Account(self.turn, Box::new(work)));
    }

    /// Have the app do `work`, which answers now or later. An error when it will never answer: wisp
    /// ends, or the user logged in or out meanwhile.
    fn ask<T: Send + 'static>(&self, work: impl FnOnce(&mut App, Sender<T>) + Send + 'static) -> Result<T, Fault> {
        let (reply, answer) = mpsc::channel();
        self.tell(move |app| {
            work(app, reply);
            Ok(false)
        });
        answer.recv().map_err(|_| Fault::Other("It was stopped.".to_string()))
    }

    /// As `ask`, for work that can have to wait for the porter: None says so.
    fn insist<T: Send + 'static>(&self, work: impl Fn(&mut App) -> Option<Res<T>> + Clone + Send + 'static) -> Result<T, Fault> {
        let end = Instant::now() + READ;
        loop {
            let work = work.clone();
            let done = self.ask(move |app, reply| drop(reply.send(work(app).map(|done| done.map_err(|e| e.to_string())))))?;
            match done {
                Some(done) => return done.map_err(Fault::Other),
                None if Instant::now() > end => return Err(Fault::Other(BUSY.to_string())),
                None => std::thread::sleep(Duration::from_millis(300)),
            }
        }
    }
}

impl Desk for Hand {
    fn files<T: Send + 'static>(&mut self, work: impl FnOnce(&Files) -> io::Result<T> + Send + 'static) -> Result<T, Fault> {
        self.ask(move |app, reply| drop(reply.send(work(&app.account.files).map_err(|e| e.to_string()))))?.map_err(Fault::Other)
    }

    fn read(&mut self, name: &str, logins: bool) -> Result<Option<Now>, Fault> {
        let end = Instant::now() + READ;
        loop {
            let name = name.to_string();
            match self.ask(move |app, reply| app.account_read(&name, logins, reply))? {
                Read::Now(now) => return Ok(Some(*now)),
                Read::Busy if Instant::now() < end => std::thread::sleep(Duration::from_millis(300)),
                Read::Busy | Read::Failed => return Ok(None),
            }
        }
    }

    fn receive(&mut self, id: String, held: Held, text: String) -> Result<(), Fault> {
        self.insist(move |app| app.account_receive(&id, &held, &text))
    }

    fn remove(&mut self, name: String) -> Result<(), Fault> {
        self.insist(move |app| (!app.sharing.moving(&name)).then(|| app.remove(&name)))
    }

    fn clean(&mut self, id: String, leaving: bool) -> Result<(), Fault> {
        self.files(|_| Ok(()))?; // what the user did up to now is noted
        self.ask(move |app, reply| {
            let name = app.account.files.find(&id);
            let changed = name.as_ref().is_some_and(|n| app.account.touched.contains(n));
            let awake = !leaving && name.is_some_and(|n| app.live.contains_key(&n));
            let done = if changed { Ok(()) } else { app.account.files.clean(&id, awake) };
            let _ = reply.send(done.map_err(|e| e.to_string()));
        })?
        .map_err(Fault::Other)
    }

    fn progress(&mut self, what: &'static str, done: usize, all: usize) {
        self.tell(move |app| {
            app.account.step = (what, done, all);
            app.account_show();
            Ok(false)
        });
    }

    fn pulled(&mut self) {
        self.tell(|app| {
            if !app.account.about.first {
                return Ok(false);
            }
            let waited = !app.may_use();
            app.account.about.first = false;
            app.account.keep();
            if waited && app.may_use() {
                app.restore()?;
            }
            Ok(true)
        });
    }
}

/// This device's name, for the user's other ones.
fn device_name() -> String {
    #[cfg(target_os = "macos")]
    let name = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output().ok().and_then(|o| String::from_utf8(o.stdout).ok());
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(target_os = "linux")]
    let name = fs::read_to_string("/etc/hostname").ok();
    let name: String = name.unwrap_or_default().trim().chars().filter(|c| !c.is_control()).take(60).collect();
    let name = name.trim().to_string();
    match name.is_empty() {
        false => name,
        true if cfg!(target_os = "macos") => "Mac".to_string(),
        true if cfg!(windows) => "Windows PC".to_string(),
        true => "Computer".to_string(),
    }
}

/// The shortest password an account may have.
const PASSWORD: usize = 10;

fn good_password(password: &str) -> Result<(), String> {
    if password.chars().count() < PASSWORD { Err(format!("Use {PASSWORD} characters or more for the password.")) } else { Ok(()) }
}

/// What came of logging in, on whatever way.
struct Entered {
    user: String,
    device: String,
    session: String,
    data: Key,
    /// Of an account that was just made.
    recovery: Option<Recovery>,
}

fn log_in(wire: &Net, user: &str, password: &str, device: String) -> Result<Entered, Fault> {
    let root = Root::new(user, password);
    let login = account::login(wire, user, &root, &device)?;
    let data = account::unwrap_data(&root.wrap(), &login.wrapped).ok_or_else(|| Fault::Other("The server's answer made no sense.".to_string()))?;
    Ok(Entered { user: user.to_string(), device, session: login.session, data, recovery: None })
}

fn make(wire: &Net, draft: &Draft, tried: bool, password: &str, device: String) -> Result<Entered, Fault> {
    let root = Root::new(&draft.user, password);
    let made = account::create(wire, &account::New { user: &draft.user, root: &root, data: &draft.data, recovery: &draft.recovery, device: &device });
    match made {
        Ok(session) => Ok(Entered { user: draft.user.clone(), device, session, data: draft.data, recovery: Some(draft.recovery) }),
        // It may be the one made a moment ago, whose answer got lost: then the password opens it, and
        // the same key is in it.
        Err(Fault::Taken) if tried => match log_in(wire, &draft.user, password, device) {
            Ok(entered) if entered.data == draft.data => Ok(Entered { recovery: Some(draft.recovery), ..entered }),
            _ => Err(Fault::Taken),
        },
        Err(why) => Err(why),
    }
}

/// Whether record `id` cannot be taken in now, for the porter is at work on (`at`) a profile that
/// this would change.
fn must_wait(files: &Files, id: &str, text: &str, at: impl Fn(&str) -> bool) -> bool {
    // The one that is this record here, and one that only has the name it comes with: that one is
    // renamed, and the porter would go on with the record's profile as if it were the one it began.
    files.find(id).is_some_and(|name| at(&name)) || Shared::from_json(text).is_some_and(|got| at(&got.name))
}

/// What a record that was taken in answers the sync with, after its profile was woken again.
/// It is here whether or not the profile can wake now, so that is for the user to hear, not a sync to
/// fail on.
fn taken_in(reopened: Res, say: impl FnOnce(&str)) -> Res {
    if let Err(why) = reopened {
        say(&why.to_string());
    }
    Ok(())
}

impl App {
    /// wisp starts: go on where it was, also in the middle of a removal.
    pub fn account_start(&mut self) {
        let a = &mut self.account;
        a.files.empty_trash();
        a.files.wake();
        a.about = a.files.about();
        a.read_secrets();
        if let Err(e) = a.finish_lock() {
            a.problem = format!("wisp could not read what waits for your account: {e}");
        }
        if matches!(a.about.place, Place::Moved | Place::Leaving) {
            self.account_empty();
        }
        // Whether another device took over meanwhile.
        self.account.look_at = Some(Instant::now());
    }

    /// Whether profiles may be opened: someone is logged in, and what the account has is here.
    pub fn may_use(&self) -> bool {
        self.account.gate().is_empty() && self.account.quit.is_none()
    }

    // ---- what changed ----

    /// Something of profile `name` changed: letters of `sync::Files::note`.
    pub fn touch(&mut self, name: &str, letters: &str) {
        let a = &mut self.account;
        if a.free || !a.logged_in() {
            return;
        }
        a.touched.insert(name.to_string());
        let _ = a.files.note(Some(name), letters);
    }

    /// The web view of `name` just closed.
    pub fn slept(&mut self, name: &str) {
        self.touch(name, "l");
    }

    // ---- syncing ----

    /// Ask the server whether another device took over: when wisp comes to the front.
    pub fn sync_look(&mut self) {
        self.account_sync(Goal::Look);
    }

    pub fn account_due(&self) -> Instant {
        self.account.due(Instant::now())
    }

    pub fn account_tick(&mut self) -> Option<Res> {
        let a = &mut self.account;
        if a.quit.is_some() {
            return None; // `quit_now` looks at the time
        }
        a.look_at = None;
        self.account_sync(if self.account.about.first { Goal::Full } else { Goal::Look });
        None
    }

    /// Start a sync, or have it follow the one that runs. False: there is no way to.
    fn account_sync(&mut self, goal: Goal) -> bool {
        let a = &mut self.account;
        if a.unread {
            a.read_secrets();
        }
        if a.running.is_some() {
            // What runs asks whether another device took over anyway.
            a.next = a.next.max(Some(goal).filter(|g| *g != Goal::Look));
            return true;
        }
        if let Err(e) = a.finish_lock() {
            a.problem = format!("wisp could not get the profiles on this device ready for your account: {e}");
            return false;
        }
        let (Some(token), Some(data), Some(api)) = (a.secrets.session.clone(), a.secrets.data, a.api.clone()) else {
            // Nothing says who this device is, but for its profiles. They stay.
            a.logged_out |= !a.unread && a.logged_in();
            return false;
        };
        if !a.logged_in() || a.logged_out {
            return false;
        }
        a.running = Some(goal);
        a.step = ("", 0, 0);
        let (user, mut hand) = (a.about.user.clone(), Hand { tx: self.proxy.clone(), turn: a.turn });
        std::thread::spawn(move || {
            let wire = Net(api);
            let session = Session { wire: &wire, user: &user, token: &token };
            let end = Sync { session, data, desk: &mut hand }.run(goal);
            hand.tell(move |app| app.account_done(end));
        });
        true
    }

    /// A sync is over. Whether the sidebar must be told everything.
    fn account_done(&mut self, end: Result<End, Fault>) -> Res<bool> {
        let a = &mut self.account;
        a.running = None;
        a.step = ("", 0, 0);
        let now = Instant::now();
        let full = !matches!(end, Ok(End::Looked));
        match end {
            Ok(End::Replaced(other, left)) => {
                self.account_moved(other, left);
                return Ok(true);
            }
            Ok(done) => {
                a.fails = 0;
                a.problem.clear();
                if let End::Synced(left) = done {
                    a.troubles = left;
                    a.about.synced = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64);
                    a.about.first = false;
                }
                if full {
                    a.keep();
                }
            }
            Err(why) => {
                a.problem = why.text();
                if why == Fault::LoggedOut {
                    // Nothing is removed for that: the profiles stay, and wisp works on.
                    a.logged_out = true;
                } else {
                    a.fails = a.fails.saturating_add(1);
                    a.look_at = a.about.first.then(|| now + pause(a.fails));
                }
            }
        }
        if let Some(next) = a.next.take()
            && self.account_sync(next)
        {
            return Ok(full);
        }
        if self.account.leave == Leave::Syncing {
            self.account_leave_or_ask();
        }
        self.account_show();
        Ok(full)
    }

    /// For `Hand::read`: what profile `name` is now.
    fn account_read(&mut self, name: &str, logins: bool, reply: Sender<Read>) {
        let dir = self.root.join(name);
        if !dir.is_dir() {
            let _ = reply.send(Read::Failed);
            return;
        }
        // Half of its logins are in another place: reading it now would save that as all it has.
        if logins && self.unmoved(name) {
            let _ = reply.send(Read::Failed);
            return;
        }
        if logins && self.sharing.busy() {
            let _ = reply.send(Read::Busy);
            return;
        }
        // An awake profile's address is newer than the one in its folder.
        if let Some(url) = self.live.get(name).and_then(super::Profile::address).filter(|u| u.starts_with("http")) {
            let _ = network::write_atomic(&dir.join("last_url"), url.as_bytes(), false);
        }
        self.account.touched.remove(name); // from here on anything new is for the next sync
        if !logins {
            return self.account_say(name, None, &reply);
        }
        if self.read_logins(name, reply.clone()).is_err() {
            self.account.touched.insert(name.to_string());
            let _ = reply.send(Read::Failed);
        }
    }

    /// The answer of `account_read`. By now the profile can have another name, or be gone.
    pub fn account_say(&self, name: &str, mut logins: Option<Logins>, reply: &Sender<Read>) {
        let files = &self.account.files;
        if let Some(logins) = &mut logins {
            for origin in files.missed(name) {
                if !logins.storage.iter().any(|(o, _)| *o == origin) {
                    logins.asked.remove(&origin);
                }
            }
        }
        let there = files.root.join(name).is_dir();
        let _ = reply.send(match files.local(name) {
            _ if !there => Read::Busy,
            Ok(local) => Read::Now(Box::new(Now { local, logins, held: files.held(Some(name)) })),
            Err(_) => Read::Failed,
        });
    }

    /// For `Hand::receive`. None: not now, its logins are being put in place.
    fn account_receive(&mut self, id: &str, held: &Held, text: &str) -> Option<Res> {
        let files = self.account.files.clone();
        let mine = files.find(id);
        if must_wait(&files, id, text, |name| self.sharing.holds(name)) {
            return None;
        }
        let was = mine.as_ref().map(|name| (self.live.contains_key(name), self.active.as_ref() == Some(name)));
        if let Some(name) = &mine {
            self.yield_read();
            self.shut(name); // what it had is replaced
        }
        let done = files.receive(id, held, text, &mut |old, new| self.rename(old, new).map_err(|e| io::Error::other(e.to_string())));
        let name = match done {
            Ok(name) => name,
            Err(e) => return Some(Err(e.into())),
        };
        self.ghosts.retain(|(ghost, _)| *ghost != name); // the name is a real profile's
        let dir = self.root.join(&name);
        for (set, flag) in [(&mut self.pinned, Self::PINNED), (&mut self.lite, Self::LITE)] {
            if dir.join(flag).exists() { set.insert(name.clone()) } else { set.remove(&name) };
        }
        self.remember_net(&name);
        self.account.touched.remove(&name);
        let reopened = match was {
            Some((_, true)) => self.open(&name, None),
            Some((true, false)) => self.load(&name, None),
            _ => Ok(()),
        };
        Some(taken_in(reopened, |why| drop(self.ui.evaluate_script(&format!("fail({})", js_string(why))))))
    }

    // ---- profiles that were never opened here ----

    /// Whether the logins of `name` are still in its record only.
    pub fn waits(&self, name: &str) -> bool {
        self.account.files.item(Some(name.to_string())).waits
    }

    /// Put what waits in the record of `name` into its web view, then open it.
    pub fn place(&mut self, name: &str, show: bool, url: Option<&str>) -> Res {
        self.account.finish_lock()?;
        self.yield_read();
        if self.sharing.busy() {
            if self.sharing.placing() {
                self.account.wish = Some((name.to_string(), show, url.map(str::to_string))); // the last click counts
                return Ok(());
            }
            return Err(BUSY.into());
        }
        let a = &self.account;
        let dir = self.root.join(name);
        let data = a.secrets.data.ok_or("wisp cannot read this device's login now, so this profile cannot open yet.")?;
        let id = a.files.item(Some(name.to_string())).id;
        let held = a.files.held(Some(name)).ok_or("The profile's copy on this device cannot be read.")?;
        let got = account::open_record(&data, &id, held.version, &held.sealed)
            .and_then(|text| Shared::from_json(&text))
            .ok_or_else(|| format!("The logins that wait for {name} cannot be opened with this account's key. If they came from another account, log in to that one again."))?;
        #[cfg(any(target_os = "macos", windows))]
        if held.used {
            // It was open here before, or wisp ended half way through this. Old logins must not mix with new.
            self.drop_store(name);
            self.sharing.session.remove(name);
            network::new_store_id(&dir)?;
        }
        #[cfg(target_os = "linux")]
        if held.used {
            super::drop_site_data(&dir)?;
            self.sharing.session.remove(name);
        }
        self.account.files.placing(name)?;
        sharing::end_move(&dir); // what waits in the record replaces whatever was on the move
        let id = self.sharing.quiet_id();
        let porter = self.porter(name, id, network::locked(&dir))?;
        put_cookies(&porter.view, &got.cookies)?;
        self.begin(id, name, porter, got.storage, true, Then::Place { show, url: url.map(str::to_string) })
    }

    /// The porter is done with `name`.
    pub fn placed(&mut self, name: &str, show: bool, url: Option<&str>, missed: &[String]) -> Res {
        self.account.files.miss(name, missed)?;
        self.account.files.placed(name)?;
        let wish = self.account.wish.take();
        // The user has clicked another one meanwhile: that is the one to show.
        let show = show && !wish.as_ref().is_some_and(|w| w.1);
        let opened = if show { self.open(name, url) } else { self.load(name, url) };
        let wished = match &wish {
            Some((name, true, url)) => self.open(name, url.as_deref()),
            Some((name, false, url)) => self.load(name, url.as_deref()),
            None => Ok(()),
        };
        let woken = self.pump();
        opened.and(wished).and(woken)
    }

    /// The sites the account knows of for `name`.
    pub fn known_sites(&self, name: &str) -> Vec<String> {
        let a = &self.account;
        let id = a.files.item(Some(name.to_string())).id;
        let text = a.files.held(Some(name)).zip(a.secrets.data).and_then(|(held, data)| account::open_record(&data, &id, held.version, &held.sealed));
        text.map(|text| record::origins(&text)).unwrap_or_default()
    }

    // ---- logging in and out ----

    /// The profiles that are safe on the server go from here. The one place that removes profiles
    /// because of the account; it runs when the server said in full that another device took over, or
    /// when the user logged out, and again at the next start if it was cut short.
    fn account_empty(&mut self) {
        let leaving = self.account.about.place == Place::Leaving;
        let names = if leaving { self.account.files.names() } else { self.account.files.safe() };
        for name in names {
            if let Err(e) = self.remove(&name) {
                self.account.problem = format!("{name} could not be removed from this device: {e}");
                if leaving {
                    return;
                }
            }
        }
        let bookmarks = if leaving { self.account.files.discard(None) } else { self.account.files.let_go() };
        if let Err(e) = bookmarks {
            self.account.problem = e.to_string();
            if leaving {
                return;
            }
        }
        match self.account.about.place {
            Place::Leaving => {
                self.account.problem.clear();
                self.account_out();
            }
            Place::Moved => self.account_drop_key(),
            _ => {}
        }
    }

    /// A device that another took over from keeps the account's key only while something here still
    /// needs it: a profile that stayed, the shared record, or a deletion the account does not know of.
    fn account_drop_key(&mut self) {
        let a = &mut self.account;
        if !a.files.names().is_empty() || a.files.held(None).is_some() || !a.files.removed().is_empty() || a.secrets.data.is_none() {
            return;
        }
        let without = Secrets { data: None, old: None, recovery: None, ..a.secrets.clone() };
        match a.vault.save(&without) {
            Ok(()) => a.secrets = without,
            Err(e) => a.problem = e.to_string(), // and again at the next start
        }
    }

    /// Nobody is logged in here any more.
    fn account_out(&mut self) {
        let a = &mut self.account;
        a.about = About::default();
        a.secrets.session = None;
        a.leave = Leave::No;
        if a.files.names().is_empty() {
            a.secrets = Secrets::default();
            a.vault.clear();
            let _ = a.files.clear();
            let _ = fs::remove_file(self.root.join(".awake"));
            if let Err(e) = a.files.set_about(&a.about) {
                a.problem = e.to_string();
            }
        } else {
            a.keep(); // the key too: what is still here is locked with it
        }
        self.account_turn();
    }

    /// As `Syncing::next_turn`, and the porter leaves what it read for the turn before.
    fn account_turn(&mut self) {
        self.account.next_turn();
        self.yield_read();
    }

    /// Everything asleep, before profiles go or everything is sent.
    fn account_hush(&mut self) {
        self.share_quit();
        self.queue.clear();
        for name in self.live.keys().cloned().collect::<Vec<_>>() {
            self.close(&name);
        }
    }

    /// The server said that another device took over, and has all it never had, but for `left`.
    fn account_moved(&mut self, other: Option<Other>, left: Vec<Trouble>) {
        let a = &mut self.account;
        (a.about.place, a.about.other, a.about.first) = (Place::Moved, other, false);
        self.account_hush(); // after that: a page that closes now is no change to be sent
        let a = &mut self.account;
        if let Err(e) = a.files.set_about(&a.about) {
            a.problem = e.to_string(); // and the server says it again at the next start
        }
        a.secrets.session = None;
        let _ = a.vault.save(&a.secrets);
        a.leave = Leave::No;
        a.problem.clear();
        a.troubles = left;
        self.account_turn();
        self.account_empty();
    }

    fn account_entered(&mut self, e: Entered) -> Res<bool> {
        let made = e.recovery.is_some();
        // The key says whether it is the same account: a name can be taken again.
        let a = &self.account;
        let again = a.about.place == Place::Here && a.about.user == e.user && !a.about.first && a.secrets.data == Some(e.data);
        self.account_turn();
        let a = &mut self.account;
        if let Err(why) = a.lock_with(e.data) {
            // What is here still needs the key from before, so nobody is logged in with the new one.
            a.error = format!("wisp could not get the profiles on this device ready for that account: {why} Try again.");
            return Ok(true);
        }
        a.secrets.session = Some(e.session);
        // Also when it is a login that finds the account that was asked for before: its code was never shown.
        let drafted = a.secrets.draft.take().filter(|d| d.data == e.data).map(|d| d.recovery);
        a.secrets.recovery = e.recovery.or(drafted);
        a.about = About { user: e.user, device: e.device, place: Place::Here, other: None, synced: if again { a.about.synced } else { 0 }, first: !made && !again };
        a.keep();
        a.leave = Leave::No;
        (a.error, a.note) = (String::new(), String::new());
        a.troubles.clear();
        self.account_sync(Goal::Full);
        Ok(true)
    }

    /// Everything was tried to be sent. Log out, or say what would be lost.
    fn account_leave_or_ask(&mut self) {
        let a = &mut self.account;
        let names = a.left_behind();
        if names.is_empty() {
            return self.account_leave();
        }
        let why = a.troubles.first().map_or_else(|| a.problem.clone(), |t| t.why.clone());
        a.leave = Leave::Asking(names, why);
    }

    /// Written down before anything goes: from here on wisp, also started again, only finishes it.
    pub(crate) fn account_decide_to_leave(&mut self) -> bool {
        let a = &mut self.account;
        a.about.place = Place::Leaving;
        if let Err(e) = a.files.set_about(&a.about) {
            a.about.place = Place::Here;
            a.leave = Leave::Asking(Vec::new(), format!("wisp could not write to its folder: {e}"));
            return false;
        }
        true
    }

    /// Log out once there is a backup or the user has agreed to discard the changes.
    fn account_leave(&mut self) {
        if !self.account_decide_to_leave() {
            return;
        }
        let a = &mut self.account;
        // The server forgets this device. If it does not hear of it, nothing is lost by that.
        if let (Some(token), Some(api)) = (a.secrets.session.clone(), a.api.clone()) {
            let user = a.about.user.clone();
            std::thread::spawn(move || Session { wire: &Net(api), user: &user, token: &token }.release());
        }
        self.account_empty();
    }

    /// Quit from the Dock: as when the window closes, but `quit_now` alone says when, at once if
    /// there is nothing to send, so that AppKit is answered in one place.
    #[cfg(target_os = "macos")]
    pub fn dock_quit(&mut self) {
        self.by_dock = true;
        if self.account.quit.is_none() {
            self.save_awake();
            if self.account_quit() {
                self.account.quit = Some(Instant::now());
            }
        }
    }

    /// The window is closing. True: wisp may end now. Else `Syncing::quit_now` says when.
    pub fn account_quit(&mut self) -> bool {
        let sent = self.account_send_last();
        if sent && self.sharing.moves() && self.account.quit.is_none() {
            // Logins on the way to their new place get their time too.
            self.account.quit = Some(Instant::now() + QUIT);
            self.host.window.set_visible(false);
            return false;
        }
        sent
    }

    /// True: nothing is left to send.
    fn account_send_last(&mut self) -> bool {
        let a = &self.account;
        if a.free || a.quit.is_some() || !a.gate().is_empty() || a.about.place != Place::Here || a.logged_out {
            return true;
        }
        self.account_hush();
        let a = &self.account;
        if (a.files.unsaved().is_empty() && a.files.removed().is_empty()) || !self.account_sync(Goal::Quiet) {
            return true;
        }
        self.account.quit = Some(Instant::now() + QUIT);
        self.host.window.set_visible(false);
        false
    }

    // ---- the sidebar ----

    /// Do `work` on a thread, then `done` here.
    fn account_ask<T: Send + 'static>(&mut self, busy: &'static str, work: impl FnOnce(Net) -> Result<T, Fault> + Send + 'static, done: impl FnOnce(&mut App, T) -> Res<bool> + Send + 'static) -> Res {
        let api = self.account.api.clone().ok_or("This wisp has no server for accounts.")?;
        self.account.busy = busy;
        let hand = Hand { tx: self.proxy.clone(), turn: self.account.turn };
        std::thread::spawn(move || {
            let result = work(Net(api));
            hand.tell(move |app| {
                app.account.busy = "";
                match result {
                    Ok(got) => done(app, got),
                    Err(why) => {
                        app.account.error = why.text();
                        Ok(true)
                    }
                }
            });
        });
        Ok(())
    }

    /// The session, for what the user asks for in the account's own dialog.
    fn account_session(&self) -> Res<(String, String, Key)> {
        let s = &self.account.secrets;
        match (&s.session, s.data) {
            (Some(token), Some(data)) if !self.account.logged_out => Ok((self.account.about.user.clone(), token.clone(), data)),
            _ => Err("Log in again first.".into()),
        }
    }

    /// Sidebar commands of this file. False for a command that is not one of them.
    pub fn account_cmd(&mut self, cmd: &str, arg: &str) -> bool {
        if !cmd.starts_with("acct_") {
            return false;
        }
        if self.account.busy.is_empty() {
            self.account.error.clear();
            if let Err(e) = self.account_do(cmd, arg) {
                self.account.error = e.to_string();
            }
        }
        true
    }

    fn account_do(&mut self, cmd: &str, arg: &str) -> Res {
        if self.account.about.place == Place::Leaving {
            if cmd == "acct_sync" { self.account_empty(); }
            return Ok(());
        }
        // Their values are typed by the user, so they come as a JSON list.
        let typed: Vec<String> = json::parse(arg).and_then(|j| Some(j.arr()?.iter().filter_map(|v| v.str().map(str::to_string)).collect())).unwrap_or_default();
        let gate = self.account.gate();
        let out = gate == "start" || self.account.logged_out;
        match (cmd, &typed[..]) {
            ("acct_make", [user, password]) if out => {
                self.account.key_ready()?;
                let user = account::username(user)?;
                good_password(password)?;
                // With the same keys again if the answer of the first try got lost.
                let tried = self.account.secrets.draft.clone().filter(|d| d.user == user);
                let (draft, password, again) = (tried.clone().unwrap_or_else(|| Draft { user, data: account::random(), recovery: account::random() }), password.clone(), tried.is_some());
                // Kept before it is asked for: once the server has it, this is the only place with its code.
                let secrets = Secrets { draft: Some(draft.clone()), ..self.account.secrets.clone() };
                self.account.vault.save(&secrets).map_err(|e| format!("wisp could not keep the new account's keys on this device: {e}"))?;
                self.account.secrets = secrets;
                self.account_ask("Making your account…", move |wire| make(&wire, &draft, again, &password, device_name()), App::account_entered)
            }
            ("acct_login", [user, password]) if out => {
                self.account.key_ready()?;
                let (user, password) = (account::username(user)?, password.clone());
                self.account_ask("Logging in…", move |wire| log_in(&wire, &user, &password, device_name()), App::account_entered)
            }
            ("acct_recover", [user, code, password]) if out => {
                self.account.key_ready()?;
                let user = account::username(user)?;
                let code = account::recovery_read(code).ok_or("That is not a whole recovery code: it has 32 letters and digits.")?;
                good_password(password)?;
                let password = password.clone();
                let work = move |wire: Net| {
                    let (root, device) = (Root::new(&user, &password), device_name());
                    let (login, data) = account::recover(&wire, &user, &code, &root, &device)?;
                    Ok(Entered { user, device, session: login.session, data, recovery: None })
                };
                self.account_ask("Setting the new password…", work, App::account_entered)
            }
            ("acct_saved", _) if gate == "code" => {
                self.account.secrets.recovery = None;
                self.account.keep();
                self.restore()
            }
            // Not everything is here yet, and the user goes on without it.
            ("acct_skip", _) if gate == "pull" => {
                self.account.skip = true;
                self.restore()
            }
            // The dialog opened: what is not backed up may have changed since it was last told.
            ("acct_show", _) => {
                self.account_show();
                Ok(())
            }
            ("acct_sync", _) if self.account.logged_in() => {
                self.account.fails = 0;
                if self.account_sync(Goal::Full) { Ok(()) } else { Err("Log in again first.".into()) }
            }
            ("acct_password", [old, new]) if gate.is_empty() => {
                good_password(new)?;
                let (user, token, data) = self.account_session()?;
                let (old, new) = (old.clone(), new.clone());
                let work = move |wire: Net| Session { wire: &wire, user: &user, token: &token }.password(&Root::new(&user, &old), &Root::new(&user, &new), &data);
                self.account_ask("Changing the password…", work, |app, ()| {
                    app.account_say_done("Your password is changed. The recovery code stays the same.");
                    Ok(false)
                })
            }
            ("acct_logout", _) if gate.is_empty() => {
                self.save_awake();
                self.account.leave = Leave::Syncing;
                self.account_hush();
                self.account.troubles.clear();
                self.account.fails = 0;
                if !self.account_sync(Goal::Full) {
                    self.account.problem = "The server does not know this device any more. Log in again to save them.".to_string();
                    self.account.fails = 1;
                    self.account_leave_or_ask();
                }
                Ok(())
            }
            ("acct_retry", _) if matches!(self.account.leave, Leave::Asking(..)) => {
                self.account.leave = Leave::Syncing;
                self.account.fails = 0;
                if !self.account_sync(Goal::Full) {
                    self.account.fails = 1; // nothing was heard from the server
                    self.account_leave_or_ask();
                }
                Ok(())
            }
            ("acct_leave", _) if matches!(self.account.leave, Leave::Asking(..)) => {
                self.account_leave();
                Ok(())
            }
            ("acct_stay", _) if matches!(self.account.leave, Leave::Asking(..)) => {
                self.account.leave = Leave::No;
                self.restore()
            }
            ("acct_erase", [password]) if gate.is_empty() => {
                let (user, token, _) = self.account_session()?;
                let password = password.clone();
                let work = move |wire: Net| Session { wire: &wire, user: &user, token: &token }.erase(&Root::new(&user, &password));
                self.account_ask("Deleting the account…", work, |app, ()| {
                    app.save_awake();
                    app.account_hush();
                    app.account.problem.clear();
                    app.account.note = "The account and everything it kept are deleted from the server. The profiles are still on this device.".to_string();
                    let files = &app.account.files;
                    if files.has_common() {
                        files.note(None, "s")?; // the server has the bookmarks no more
                    }
                    app.account_out();
                    Ok(true)
                })
            }
            _ => Ok(()), // a click that came too late for what is on screen now
        }
    }

    /// Something was asked for in the account's dialog, and is done.
    fn account_say_done(&self, text: &str) {
        self.account_show();
        let _ = self.ui.evaluate_script(&format!("acctdone({})", js_string(text)));
    }

    /// Something a thread needs. Whether the sidebar must be told everything.
    pub fn account_work(&mut self, turn: u64, work: Work) -> Res<bool> {
        if turn == self.account.turn { work(self) } else { Ok(false) }
    }

    /// Tell the sidebar about the account alone.
    fn account_show(&self) {
        let _ = self.ui.evaluate_script(&format!("acct({})", self.account_state()));
    }

    pub fn account_state(&self) -> String {
        let a = &self.account;
        if a.free {
            return "null".to_string();
        }
        let gate = a.gate();
        let code = a.secrets.recovery.filter(|_| gate == "code").map(|c| account::recovery_text(&c)).unwrap_or_default();
        let list = |names: &[String]| format!("[{}]", names.iter().map(|n| js_string(n)).collect::<Vec<_>>().join(","));
        let troubles: Vec<String> = a.troubles.iter().map(|t| format!("[{},{}]", js_string(&t.name), js_string(&t.why))).collect();
        let leave = match &a.leave {
            Leave::No => "null".to_string(),
            Leave::Syncing => "{}".to_string(),
            Leave::Asking(names, why) => format!("{{\"names\":{},\"why\":{}}}", list(names), js_string(why)),
        };
        let moved = a.about.place == Place::Moved;
        let fields = [
            ("gate", js_string(gate)),
            ("user", js_string(&a.about.user)),
            ("device", js_string(&a.about.device)),
            ("other", js_string(a.about.other.as_ref().map_or("", |o| &o.device))),
            ("moved", moved.to_string()),
            ("out", a.logged_out.to_string()),
            ("unsure", (a.fails > 0).to_string()),
            ("synced", a.about.synced.to_string()),
            ("unbacked", list(&if a.logged_in() { a.unbacked() } else { Vec::new() })),
            ("open", (a.logged_in() && !self.live.is_empty()).to_string()),
            ("syncing", (a.running.is_some_and(|g| g != Goal::Look) || a.next.is_some_and(|g| g != Goal::Look)).to_string()),
            ("step", format!("[{},{},{}]", js_string(a.step.0), a.step.1, a.step.2)),
            ("count", if gate == "start" { a.files.names().len() } else { 0 }.to_string()),
            ("shared", js_string(if gate == "start" && a.files.has_common() { SHARED } else { "" })),
            ("busy", js_string(a.busy)),
            ("error", js_string(&a.error)),
            ("problem", js_string(&a.problem)),
            ("note", js_string(&a.note)),
            ("troubles", format!("[{}]", troubles.join(","))),
            ("leave", leave),
            ("code", js_string(&code)),
        ];
        format!("{{{}}}", fields.map(|(k, v)| format!("\"{k}\":{v}")).join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn device() -> (Scratch, Syncing) {
        let dir = std::env::temp_dir().join(format!("wisp-syncing-{}-{}", std::process::id(), account::hex_of(&account::random::<4>())));
        fs::create_dir_all(&dir).unwrap();
        let s = Syncing::new(&dir);
        (Scratch(dir), s)
    }

    #[test]
    fn failures_are_waited_out_longer_each_time_but_never_past_five_minutes() {
        let secs: Vec<u64> = (0..9).map(|n| pause(n).as_secs()).collect();
        // The first try again is quick: another device may be waiting for this one, for 40 seconds.
        assert_eq!(secs, [5, 5, 30, 60, 120, 240, 300, 300, 300]);
        assert_eq!(pause(u32::MAX).as_secs(), 300);
    }

    #[test]
    fn a_folder_that_is_not_the_real_one_has_no_server() {
        if std::env::var_os("WISP_ACCOUNT_API").is_none() {
            assert_eq!(device().1.api, None);
        }
    }

    #[test]
    fn wisp_is_usable_only_when_someone_is_logged_in_and_all_is_here() {
        let (_dir, mut s) = device();
        assert_eq!(s.gate(), "start");
        s.about.place = Place::Moved;
        s.skip = true;
        assert_eq!(s.gate(), "start");
        s.about.place = Place::Leaving;
        assert_eq!(s.gate(), "wait", "a confirmed logout must finish before another login");
        s.skip = false;
        s.about = About { place: Place::Here, first: true, ..About::default() };
        assert_eq!(s.gate(), "pull");
        s.skip = true;
        assert_eq!(s.gate(), "", "the user does not want to wait for the server");
        (s.skip, s.about.first) = (false, false);
        assert_eq!(s.gate(), "");
        s.logged_out = true;
        assert_eq!(s.gate(), "", "a 401 takes nothing away");
        s.secrets.recovery = Some([1; 20]);
        assert_eq!(s.gate(), "code");
        s.secrets.recovery = None;
        s.leave = Leave::Syncing;
        assert_eq!(s.gate(), "leave");
        s.free = true;
        assert_eq!(s.gate(), "");
    }

    /// A profile whose logins wait, locked with `key`.
    fn waiting(s: &Syncing, name: &str, key: &Key) {
        let text = r#"{"wisp":"1","name":"work","cookies":[]}"#;
        let id = account::hex_of(&account::random::<16>());
        let held = Held { version: 1, mark: "m".into(), waits: true, used: false, sealed: account::seal_record(key, &id, 1, text) };
        fs::create_dir_all(s.files.root.join(".account")).unwrap();
        s.files.receive(&id, &held, &text.replace("work", name), &mut |_, _| Ok(())).unwrap();
    }

    fn opens(s: &Syncing, name: &str) -> bool {
        let (item, held) = (s.files.item(Some(name.into())), s.files.held(Some(name)).unwrap());
        account::open_record(&s.secrets.data.unwrap(), &item.id, held.version, &held.sealed).is_some()
    }

    #[test]
    fn the_key_from_before_goes_only_when_nothing_needs_it() {
        let (_dir, mut s) = device();
        s.secrets.data = Some([1; 32]);
        waiting(&s, "one", &[1; 32]);
        waiting(&s, "two", &[1; 32]);
        // Cut short half way to a second account, and then it is a third.
        s.files.fuse.store(2, std::sync::atomic::Ordering::SeqCst);
        assert!(s.lock_with([2; 32]).is_err());
        assert!(s.lock_with([3; 32]).is_err(), "not while the second is not done");
        s.files.fuse.store(i64::MAX, std::sync::atomic::Ordering::SeqCst);
        s.lock_with([3; 32]).unwrap();
        assert!(opens(&s, "one") && opens(&s, "two"));
        assert!(s.secrets.old.is_none() && s.secrets.data == Some([3; 32]));
        s.vault.clear();
    }

    #[test]
    fn nobody_logs_in_over_a_key_that_cannot_be_read_and_is_needed() {
        let (_dir, mut s) = device();
        s.unread = true; // as when the Keychain is locked
        assert!(s.key_needed().is_ok(), "nothing here waits for it");
        waiting(&s, "one", &[1; 32]);
        assert!(s.key_needed().unwrap_err().to_string().contains("one"));
        s.unread = false;
        assert!(s.key_needed().is_ok());
    }

    #[test]
    fn nobody_logs_in_over_the_key_of_unsaved_bookmarks() {
        let (_dir, mut s) = device();
        s.unread = true;
        let held = |version| Held { version, mark: "m".into(), waits: false, used: false, sealed: vec![1] };
        s.files.took(account::COMMON, &held(3)).unwrap();
        assert!(s.key_needed().is_ok(), "the server has them");
        s.files.took(account::COMMON, &held(0)).unwrap();
        assert!(s.key_needed().unwrap_err().to_string().contains(crate::sync::SHARED));
    }

    #[test]
    fn logging_out_does_not_silently_forget_a_deletion_the_account_has_not_heard_of() {
        let (_dir, s) = device();
        waiting(&s, "one", &[1; 32]);
        assert!(s.left_behind().is_empty(), "the account has all of it");
        s.files.deleting("one").unwrap();
        s.files.discard(Some("one")).unwrap();
        assert_eq!(s.left_behind(), ["Deleted profiles"], "it would come back at the next login");
    }

    #[test]
    fn logging_out_asks_when_the_server_did_not_say_it_still_has_the_account() {
        let (_dir, mut s) = device();
        waiting(&s, "one", &[1; 32]);
        assert!(s.left_behind().is_empty());
        s.fails = 1; // the sync before logging out did not get through: the account may be deleted
        assert_eq!(s.left_behind(), ["one"]);
        (s.fails, s.logged_out) = (0, true);
        assert_eq!(s.left_behind(), ["one"]);
    }

    #[test]
    fn nothing_stays_busy_with_what_was_asked_in_the_turn_before() {
        let (_dir, mut s) = device();
        // The password is being changed when the server says that another device took over. The
        // answer is of the turn before, so nobody listens to it.
        s.busy = "Changing the password…";
        let turn = s.turn;
        s.next_turn();
        assert_ne!(s.turn, turn);
        assert_eq!(s.busy, "", "while it says busy, no button of the account does anything");
    }

    #[test]
    fn a_record_waits_while_the_porter_is_at_a_profile_that_would_give_way_to_it() {
        let (_dir, s) = device();
        // "work" is only on this device, and the porter moves its logins to where its new proxy has
        // them. The account's "work" must not take the name under its feet: the logins and the proxy
        // would end up in the account's profile.
        fs::create_dir_all(s.files.root.join("work")).unwrap();
        let id = account::hex_of(&account::random::<16>());
        let text = r#"{"wisp":"1","name":"work","cookies":[]}"#;
        assert!(must_wait(&s.files, &id, text, |name| name == "work"));
        assert!(!must_wait(&s.files, &id, text, |name| name == "other"));
        assert!(!must_wait(&s.files, &id, text, |_| false));
    }

    #[test]
    fn a_profile_that_cannot_wake_again_now_does_not_fail_what_was_taken_in() {
        let mut said = String::new();
        assert!(taken_in(Err(BUSY.into()), |why| said = why.to_string()).is_ok());
        assert_eq!(said, BUSY, "the user is still told");
    }

    #[test]
    fn when_the_next_sync_is_due() {
        let (_dir, mut s) = device();
        let now = Instant::now();
        s.look_at = Some(now);
        assert!(s.due(now) > now + NEVER / 2, "nobody is logged in");
        s.about.place = Place::Here;
        assert_eq!(s.due(now), now, "once, at the start");
        s.look_at = None;
        assert!(s.due(now) > now + NEVER / 2, "and then not again by itself: nothing is asked while wisp is just used");
        s.look_at = Some(now + pause(1));
        s.running = Some(Goal::Quiet);
        assert!(s.due(now) > now + NEVER / 2);
        s.quit = Some(now + QUIT);
        assert_eq!(s.due(now), now + QUIT, "wisp does not hang when the user quits");
        (s.running, s.quit, s.logged_out) = (None, None, true);
        assert!(s.due(now) > now + NEVER / 2, "it asks no more until the user logs in again");
    }
}
