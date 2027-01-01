//! Keeping the account's profiles the same here and on the server: what is on disk about each
//! profile, what a sync decides, and the sync itself, on a thread of its own (the app's side is
//! `syncing.rs`; docs/superpowers/specs/2026-12-30-accounts-design.md).
//!
//! In a profile's folder:
//! - `account_id`: the name of its record, kept through a rename.
//! - `account_record`: the record this device and the server agreed on last, sealed as the server has
//!   it, after a line with its version, its mark (`record::mark`), whether it `waits` to be put into
//!   the web view, and its id, which counts before `account_id`: so an id changes in one write with
//!   the seal that is bound to it. Version 0: never sent.
//! - `account_changed`: letters. `s` a setting changed, `l` logins may have, `a` awake since the last
//!   sync, `b` too big to send.
//! - `account_sending`: version of what is on its way, and the mark of everything that was tried as
//!   that version, so that an answer that got lost is recognised.
//! - `account_missed`: sites whose saved data could not be put into the web view.
//! - `account_seen`: sites it was on, to be asked for their saved data.
//!
//! The record of what belongs to no profile is in `.account/common`, with the bookmarks as they are
//! now beside it (`bookmarks`). Its letters also: `e`, they were edited while they were being sent;
//! `o`, the server has dropped it or gone back on it, and what is here may be the only good copy.
//!
//! Every write replaces a whole file, and they are in such an order that wisp can be killed between
//! any two. **A profile is removed only by `remove`, and only for what the server said in full.**

use crate::{
    account::{self, COMMON, Fault, Key, Other, Remote, Session, State},
    json::{self, Json},
    network,
    record::{self, Local, Logins, Page},
    share::{self, Shared},
    userscripts::js_string,
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The account's folder, next to the profiles. No profile can have this name.
pub const DIR: &str = ".account";
const ID: &str = "account_id";
const RECORD: &str = "account_record";
const CHANGED: &str = "account_changed";
const SENDING: &str = "account_sending";
const MISSED: &str = "account_missed";
const SEEN: &str = "account_seen";
const MARKS: &str = "bookmarks";
/// The start page and search engine as they were last chosen here, until the account's copy takes over.
const CHOSEN: &str = "settings";
/// The same two as wisp reads them, beside the profiles: they work without an account too.
const HOME_PAGE: &str = ".home";
const GOOGLE: &str = ".google";
/// Sites remembered for a profile; as many as are asked for their saved data.
const SEEN_MAX: usize = 200;
/// Records fetched at the same time.
const AT_ONCE: usize = 6;
/// After a round that took this long, another device may have come meanwhile.
const LONG: Duration = Duration::from_secs(10);

/// What the account is to this device.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Place {
    /// Nobody is logged in.
    #[default]
    Out,
    /// This is the device the account is on.
    Here,
    /// Another device took over. The profiles that are safe on the server still have to go from here.
    Moved,
    /// The user logged out and everything is sent, or said it may go. The same.
    Leaving,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub user: String,
    pub device: String,
    pub place: Place,
    pub other: Option<Other>,
    /// The last sync that got through, in ms since 1970.
    pub synced: u64,
    /// Logged in, and what the account has is not here yet.
    pub first: bool,
}

/// A record as it is kept here.
#[derive(Clone, PartialEq)]
pub struct Held {
    pub version: u64,
    pub mark: String,
    pub waits: bool,
    /// While it waits: the web view holds something of before, which must not mix with it.
    pub used: bool,
    pub sealed: Vec<u8>,
}

/// One thing the account keeps: a profile, or (no name) the record of what belongs to none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub name: Option<String>,
    /// Empty: it has none yet.
    pub id: String,
    pub version: u64,
    pub mark: String,
    pub waits: bool,
    pub used: bool,
    pub settings: bool,
    pub logins: bool,
    pub awake: bool,
    pub big: bool,
    /// The shared record only: the server has less than this device saw.
    pub older: bool,
    pub sending: Option<(u64, Vec<String>)>,
}

impl Item {
    pub fn changed(&self) -> bool {
        self.version == 0 || self.settings || self.logins
    }

    /// It has something the server does not have, or may not have.
    pub fn unsaved(&self) -> bool {
        self.changed() || self.awake || self.big || self.older
    }

    /// What to call it to the user.
    pub fn title(self) -> String {
        self.name.unwrap_or_else(|| SHARED.to_string())
    }
}

/// The account's files under the profiles' folder.
#[derive(Clone)]
pub struct Files {
    pub root: PathBuf,
    /// How many more steps until the test's "kill".
    #[cfg(test)]
    pub fuse: std::sync::Arc<std::sync::atomic::AtomicI64>,
}

impl Files {
    pub fn new(root: &Path) -> Files {
        Files {
            root: root.to_path_buf(),
            #[cfg(test)]
            fuse: std::sync::Arc::new(i64::MAX.into()),
        }
    }

    /// Every change to the disk asks here first.
    fn step(&self) -> io::Result<()> {
        #[cfg(test)]
        if self.fuse.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) <= 0 {
            return Err(io::Error::other("killed"));
        }
        Ok(())
    }

    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.step()?;
        network::write_atomic(path, data, true)
    }

    /// For what may be lost when the power goes: waiting for the disk each time would be felt with
    /// hundreds of profiles.
    fn jot(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.step()?;
        // Whole or not at all: an emptied note would say that nothing changed, and the profile could go.
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        fs::write(&tmp, data)?;
        fs::rename(&tmp, path)
    }

    fn unlink(&self, path: &Path) -> io::Result<()> {
        self.step()?;
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn rename(&self, old: &str, new: &str) -> io::Result<()> {
        self.step()?;
        fs::rename(self.root.join(old), self.root.join(new))
    }

    fn home(&self) -> PathBuf {
        self.root.join(DIR)
    }

    /// The folder of a profile, or (no name) of the record of what belongs to none.
    fn dir(&self, name: Option<&str>) -> PathBuf {
        name.map_or_else(|| self.home().join("common"), |name| self.root.join(name))
    }

    pub fn about(&self) -> About {
        let text = fs::read_to_string(self.home().join("about")).unwrap_or_default();
        let Some(all) = json::parse(&text) else { return About::default() };
        let word = |key: &str| all.get(key).and_then(Json::str).unwrap_or_default().to_string();
        let number = |of: &Json, key: &str| of.get(key).and_then(Json::num).unwrap_or(0.0) as u64;
        About {
            user: word("user"),
            device: word("device"),
            place: match word("place").as_str() {
                "here" => Place::Here,
                "moved" => Place::Moved,
                "leaving" => Place::Leaving,
                _ => Place::Out,
            },
            other: all.get("other").and_then(|o| Some(Other { device: o.get("device")?.str()?.to_string(), at: number(o, "at") })),
            synced: number(&all, "synced"),
            first: all.get("first").and_then(Json::bool).unwrap_or(false),
        }
    }

    pub fn set_about(&self, about: &About) -> io::Result<()> {
        fs::create_dir_all(self.home())?;
        let place = match about.place {
            Place::Out => "out",
            Place::Here => "here",
            Place::Moved => "moved",
            Place::Leaving => "leaving",
        };
        let other = about.other.as_ref().map_or("null".to_string(), |o| format!("{{\"device\":{},\"at\":{}}}", js_string(&o.device), o.at));
        let text = format!("{{\"user\":{},\"device\":{},\"place\":\"{place}\",\"other\":{other},\"synced\":{},\"first\":{}}}", js_string(&about.user), js_string(&about.device), about.synced, about.first);
        self.write(&self.home().join("about"), text.as_bytes())
    }

    /// Every profile's name.
    pub fn names(&self) -> Vec<String> {
        let names = fs::read_dir(&self.root).into_iter().flatten().flatten().filter(|e| e.path().is_dir());
        let mut names: Vec<String> = names.filter_map(|e| e.file_name().into_string().ok()).filter(|n| crate::valid_name(n)).collect();
        names.sort();
        names
    }

    pub fn items(&self) -> Vec<Item> {
        let mut all: Vec<Item> = self.names().into_iter().map(|name| self.item(Some(name))).collect();
        if self.has_common() {
            all.push(self.item(None));
        }
        all
    }

    pub fn item(&self, name: Option<String>) -> Item {
        let dir = self.dir(name.as_deref());
        // Read once: the sidebar asks this of every profile each time it is drawn.
        let (held, kept) = head(&dir).unzip();
        let id = self.id_with(&dir, kept);
        let (version, mark, waits, used) = held.map_or_else(Default::default, |h| (h.version, h.mark, h.waits, h.used));
        // Not to be read now: then it may have changed. Taken for unchanged, it could go from this device unsent.
        let letters = network::text_kept(&dir.join(CHANGED)).map_or_else(|_| "sl".to_string(), Option::unwrap_or_default);
        let sending = fs::read_to_string(dir.join(SENDING)).ok().and_then(|t| t.split_once(' ').and_then(|(v, m)| Some((v.parse().ok()?, m.split(' ').map(str::to_string).collect()))));
        let on = |letter| letters.contains(letter);
        Item { name, id, version, mark, waits, used, settings: on('s'), logins: on('l'), awake: on('a'), big: on('b'), older: on('o'), sending }
    }

    /// The name of the profile whose record is `id`.
    pub fn find(&self, id: &str) -> Option<String> {
        self.names().into_iter().find(|name| self.id_in(&self.root.join(name)) == id)
    }

    /// The id of the record of folder `dir`. Empty: it has none yet.
    fn id_in(&self, dir: &Path) -> String {
        self.id_with(dir, head(dir).map(|h| h.1))
    }

    /// The same, with the id its record's head gave.
    fn id_with(&self, dir: &Path, kept: Option<String>) -> String {
        if *dir == self.dir(None) {
            return COMMON.to_string();
        }
        let own = || fs::read_to_string(dir.join(ID)).unwrap_or_default();
        Some(kept.unwrap_or_else(own)).filter(|id| account::valid_id(id)).unwrap_or_default()
    }

    /// The folder of record `id`. None: it was deleted meanwhile, or never here.
    fn dir_of(&self, id: &str) -> Option<PathBuf> {
        if id == COMMON { Some(self.dir(None)) } else { self.find(id).map(|name| self.root.join(name)) }
    }

    /// The profile's record gets its id before anything of it is sent.
    pub fn id(&self, name: Option<&str>) -> io::Result<String> {
        let dir = self.dir(name);
        let id = self.id_in(&dir);
        // Empty also for a profile that is gone: there is nothing to give an id to.
        if !id.is_empty() || (name.is_some() && !dir.is_dir()) {
            return Ok(id);
        }
        let id = new_id();
        self.write(&dir.join(ID), id.as_bytes())?;
        Ok(id)
    }

    /// Remember something about a profile: letters of `account_changed`.
    pub fn note(&self, name: Option<&str>, letters: &str) -> io::Result<()> {
        let file = self.dir(name).join(CHANGED);
        let mut now = network::text_kept(&file)?.unwrap_or_default();
        let new: String = letters.chars().filter(|l| !now.contains(*l)).collect();
        if new.is_empty() {
            return Ok(());
        }
        now.push_str(&new);
        self.jot(&file, now.as_bytes())
    }

    /// Whether there are bookmarks or settings of the account here.
    pub fn has_common(&self) -> bool {
        let dir = self.dir(None);
        dir.join(RECORD).exists() || dir.join(MARKS).exists() || dir.join(CHOSEN).exists() || self.root.join(HOME_PAGE).exists() || self.root.join(GOOGLE).exists()
    }

    /// The page new profiles start on, when the user chose one.
    pub fn start_page(&self) -> Option<String> {
        fs::read_to_string(self.root.join(HOME_PAGE)).ok().map(|url| url.trim().to_string()).filter(|url| url.starts_with("http"))
    }

    /// Searches from the address box go to Google, not DuckDuckGo.
    pub fn google(&self) -> bool {
        self.root.join(GOOGLE).is_file()
    }

    /// The user chose a start page (`home`, empty for none) or a search engine (`search`).
    pub fn choose(&self, key: &str, value: &str) -> io::Result<()> {
        fs::create_dir_all(self.dir(None))?;
        let mut all = self.chosen()?;
        all.retain(|(k, _)| k != key);
        all.push((key.to_string(), value.to_string()));
        let text: Vec<String> = all.iter().map(|(k, v)| format!("{}:{}", js_string(k), js_string(v))).collect();
        self.note(None, "se")?; // first: written and not noted, it would never be sent
        self.write(&self.dir(None).join(CHOSEN), format!("{{{}}}", text.join(",")).as_bytes())?;
        self.apply(key, Some(value))
    }

    fn chosen(&self) -> io::Result<Vec<(String, String)>> {
        let text = network::text_kept(&self.dir(None).join(CHOSEN))?.unwrap_or_default();
        let all = json::parse(&text);
        Ok(["home", "search"].iter().filter_map(|k| Some((k.to_string(), all.as_ref()?.get(k)?.str()?.to_string()))).collect())
    }

    /// Put a setting where wisp reads it. None: it was taken away.
    fn apply(&self, key: &str, value: Option<&str>) -> io::Result<()> {
        let (file, text) = match key {
            "home" => (HOME_PAGE, value.filter(|url| url.starts_with("http"))),
            _ => (GOOGLE, value.filter(|engine| *engine == "google").map(|_| "1")),
        };
        let file = self.root.join(file);
        match text {
            Some(text) => self.write(&file, text.as_bytes()),
            None if file.exists() => self.unlink(&file),
            None => Ok(()),
        }
    }

    /// The text of the shared record as it was last agreed on, if it opens with `data`.
    fn common_base(&self, data: &Key) -> Option<String> {
        let held = self.held(None).filter(|h| !h.sealed.is_empty())?;
        account::open_record(data, COMMON, held.version, &held.sealed)
    }

    /// The bookmarks as they are now.
    pub fn bookmarks(&self, data: Option<&Key>) -> Vec<Page> {
        self.bookmarks_kept(data).unwrap_or_default()
    }

    /// The same, to change them and save them again: then a list that cannot be read is not an empty one.
    pub fn bookmarks_kept(&self, data: Option<&Key>) -> io::Result<Vec<Page>> {
        let text = network::text_kept(&self.dir(None).join(MARKS))?.or_else(|| self.common_base(data?));
        Ok(text.map(|t| record::bookmarks(&t)).unwrap_or_default())
    }

    fn write_marks(&self, pages: &[Page]) -> io::Result<()> {
        fs::create_dir_all(self.dir(None))?;
        let text = record::with_bookmarks(None, pages).ok_or_else(|| io::Error::other("The bookmarks could not be written."))?;
        self.write(&self.dir(None).join(MARKS), text.as_bytes())
    }

    /// The user added or removed one.
    pub fn set_bookmarks(&self, pages: &[Page]) -> io::Result<()> {
        fs::create_dir_all(self.dir(None))?;
        network::read_kept(&self.dir(None).join(MARKS))?; // `pages` is then not the whole list
        self.note(None, "se")?; // first: written and not noted, it would never be sent
        self.write_marks(pages)
    }

    /// The shared record as it should be sent now. None: what it is built on cannot be read.
    fn common_now(&self, data: &Key) -> io::Result<Option<String>> {
        let file = self.dir(None).join(CHANGED);
        let letters = network::text_kept(&file)?.unwrap_or_default();
        if letters.contains('e') {
            self.jot(&file, letters.replace('e', "").as_bytes())?;
        }
        let base = self.common_base(data);
        if base.is_none() && self.held(None).is_some_and(|h| !h.sealed.is_empty()) {
            return Ok(None);
        }
        let marks = network::text_kept(&self.dir(None).join(MARKS))?;
        let mut chosen = self.chosen()?;
        // One this account never had says what is set here, also when that was before wisp sent it.
        if self.held(None).is_none_or(|h| h.version == 0) {
            let here = [("home", self.start_page()), ("search", self.google().then(|| "google".to_string()))];
            for (key, value) in here {
                if let Some(value) = value.filter(|_| !chosen.iter().any(|(k, _)| k == key)) {
                    chosen.push((key.to_string(), value));
                }
            }
        }
        let now = match marks {
            Some(marks) => record::with_bookmarks(base.as_deref(), &record::bookmarks(&marks)),
            None if base.is_none() && !chosen.is_empty() => record::with_bookmarks(None, &[]),
            None => base,
        };
        Ok(now.and_then(|now| record::with_settings(&now, &chosen)))
    }

    /// The server's shared record `theirs`, as `held`: what was added or removed here since the one
    /// before stays on top of it.
    fn take_common(&self, mut held: Held, theirs: &str, data: &Key) -> io::Result<()> {
        let item = self.item(None);
        // This device's own, whose answer got lost: what was done here since is still to be sent.
        let own = item.sending.as_ref().is_some_and(|(version, tried)| *version == held.version && tried.contains(&held.mark));
        let base_text = self.common_base(data);
        // The start page and search engine as they are to be from now on. None: as they are.
        let mut settings = None;
        let marks = if own {
            None
        } else if self.has_common() && item.version == 0 {
            // Bookmarks that this account never had (`renew`: they came from another) join its own.
            let ours = self.common_now(data)?;
            let both = ours.and_then(|ours| record::join(theirs, &ours));
            settings = Some(both.clone().unwrap_or_else(|| theirs.to_string()));
            match both {
                Some(both) => {
                    self.note(None, "s")?; // to be sent: the mark stays the server's
                    held.sealed = account::seal_record(data, COMMON, held.version, &both);
                    Some(record::bookmarks(&both))
                }
                None => Some(record::bookmarks(theirs)),
            }
        } else if item.settings {
            // One chosen here since the record before stays on top, like a bookmark.
            let pending: Vec<_> = self.chosen()?.into_iter().filter(|(k, v)| base_text.as_deref().and_then(|t| record::setting(t, k)).unwrap_or_default() != *v).collect();
            settings = record::with_settings(theirs, &pending);
            let base = base_text.as_deref().map(record::bookmarks).unwrap_or_default();
            Some(record::three_way(&base, &self.bookmarks(Some(data)), &record::bookmarks(theirs)))
        } else {
            settings = Some(theirs.to_string());
            Some(record::bookmarks(theirs))
        };
        if let Some(now) = settings {
            for key in ["home", "search"] {
                let value = record::setting(&now, key);
                // Lacking and never there: an older wisp wrote it, and what is set here stays.
                if value.is_some() || base_text.as_deref().is_some_and(|t| record::setting(t, key).is_some()) {
                    self.apply(key, value.as_deref())?;
                }
            }
        }
        // The list first: cut short here, the next sync finds the record before and does it again.
        if let Some(marks) = marks {
            self.write_marks(&marks)?;
        }
        self.took(COMMON, &held)
    }

    /// The server has all of record `id`. A profile that is `awake` may change again any moment.
    pub fn clean(&self, id: &str, awake: bool) -> io::Result<()> {
        let Some(dir) = self.dir_of(id) else { return Ok(()) };
        if id == COMMON && fs::read_to_string(dir.join(CHANGED)).is_ok_and(|l| l.contains('e')) {
            return Ok(()); // edited since it was read
        }
        if awake { self.jot(&dir.join(CHANGED), b"a") } else { self.unlink(&dir.join(CHANGED)) }
    }

    /// wisp starts: what was awake when it ended, or was ended, may have changed since the last sync.
    pub fn wake(&self) {
        for item in self.items().into_iter().filter(|i| i.awake) {
            let _ = self.note(item.name.as_deref(), "l");
        }
    }

    pub fn held(&self, name: Option<&str>) -> Option<Held> {
        let bytes = fs::read(self.dir(name).join(RECORD)).ok()?;
        let end = bytes.iter().position(|b| *b == b'\n')?;
        let (mut held, _) = parse_head(std::str::from_utf8(&bytes[..end]).ok()?)?;
        held.sealed = bytes[end + 1..].to_vec();
        Some(held)
    }

    fn hold(&self, dir: &Path, held: &Held) -> io::Result<()> {
        self.hold_as(dir, held, &self.id_in(dir))
    }

    fn hold_as(&self, dir: &Path, held: &Held, id: &str) -> io::Result<()> {
        let stage = match (held.waits, held.used) {
            (true, true) => "waits-used",
            (true, false) => "waits",
            _ => "placed",
        };
        let head = format!("WSR1 {} {} {stage} {id}\n", held.version, held.mark);
        self.write(&dir.join(RECORD), &[head.as_bytes(), &held.sealed].concat())
    }

    /// The server and this device agree on `held` now.
    pub fn took(&self, id: &str, held: &Held) -> io::Result<()> {
        let Some(dir) = self.dir_of(id) else { return Ok(()) };
        if id == COMMON {
            fs::create_dir_all(&dir)?;
        }
        // One that was opened while this went on stays opened, or its old logins would be put over the new.
        let held = head(&dir).map_or_else(|| held.clone(), |(now, _)| Held { waits: held.waits && now.waits, used: held.used || now.used, ..held.clone() });
        self.hold(&dir, &held)?;
        self.unlink(&dir.join(SENDING))
    }

    /// Before a record goes out. False: its profile is gone, so it does not.
    pub fn sending(&self, id: &str, version: u64, mark: &str) -> io::Result<bool> {
        let Some(dir) = self.dir_of(id) else { return Ok(false) };
        // What was tried before as this version may be what arrived.
        let tried = fs::read_to_string(dir.join(SENDING)).ok().filter(|t| t.split_once(' ').is_some_and(|(v, _)| v == version.to_string()));
        let text = match tried {
            Some(tried) if tried.split(' ').any(|m| m == mark) => tried,
            Some(tried) => format!("{tried} {mark}"),
            None => format!("{version} {mark}"),
        };
        self.jot(&dir.join(SENDING), text.as_bytes()).map(|()| true)
    }

    /// The record of a profile is about to go into its web view: from here on that holds something.
    pub fn placing(&self, name: &str) -> io::Result<()> {
        match self.held(Some(name)) {
            Some(held) if held.waits && !held.used => self.hold(&self.root.join(name), &Held { used: true, ..held }),
            _ => Ok(()),
        }
    }

    /// The web view has what waited in the record. That stays, for what this wisp does not know is there.
    pub fn placed(&self, name: &str) -> io::Result<()> {
        match self.held(Some(name)) {
            Some(held) if held.waits => self.hold(&self.root.join(name), &Held { waits: false, ..held }),
            _ => Ok(()),
        }
    }

    /// The user cleared the profile's data: nothing that waits for it, or was kept for it, may come back.
    #[cfg(target_os = "macos")]
    pub fn cleared(&self, name: &str) -> io::Result<()> {
        self.placed(name)?;
        match fs::remove_file(self.root.join(name).join(MISSED)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// The sites whose saved data the browser did not take when the profile was put in place: that they
    /// have nothing now is no reason to erase what the account has.
    pub fn missed(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.root.join(name).join(MISSED)).unwrap_or_default().lines().map(str::to_string).collect()
    }

    pub fn miss(&self, name: &str, origins: &[String]) -> io::Result<()> {
        let file = self.root.join(name).join(MISSED);
        if origins.is_empty() { self.unlink(&file) } else { self.jot(&file, origins.join("\n").as_bytes()) }
    }

    /// The sites a profile was on: where to look for what they saved. On disk, for wisp can end
    /// before the backup that asks them, and a site need not leave a cookie that names it.
    pub fn seen(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.root.join(name).join(SEEN)).unwrap_or_default().lines().map(str::to_string).collect()
    }

    /// A page of `site` was up in the profile. Newest last; the oldest go when there are too many.
    pub fn saw(&self, name: &str, site: &str) -> io::Result<()> {
        let mut all = self.seen(name);
        if all.iter().any(|s| s == site) {
            return Ok(());
        }
        all.push(site.to_string());
        let from = all.len().saturating_sub(SEEN_MAX);
        self.jot(&self.root.join(name).join(SEEN), all[from..].join("\n").as_bytes())
    }

    /// What the folder of a profile says about it.
    pub fn local(&self, name: &str) -> io::Result<Local> {
        let dir = self.root.join(name);
        let text = |file: &str| fs::read_to_string(dir.join(file)).ok().map(|t| t.trim().to_string());
        let locked = network::locked(&dir);
        let proxy = network::load(&dir);
        // A login without its password: the Keychain does not give it now. That is no reason to tell the
        // account that there is none.
        let unread = !proxy.user.is_empty() && proxy.pass.is_empty() && network::has_secret(&dir);
        Ok(Local {
            name: name.to_string(),
            pinned: dir.join(super::App::PINNED).exists(),
            lite: dir.join(super::App::LITE).exists(),
            locked,
            proxy: if unread || (locked && !proxy.is_on()) { None } else { Some(proxy) },
            seed: crate::fingerprint::seed(&dir)?,
            last_url: text("last_url").filter(|u| u.starts_with("http")),
            zoom: text("zoom").and_then(|z| z.parse::<f64>().ok()).map(|z| format!("{:.0}", z * 100.0)),
            look: crate::identity::FILES.iter().filter_map(|&file| Some((file.to_string(), text(file)?))).filter(|(file, v)| v.is_empty() || crate::identity::valid(file, v)).collect(),
            ads_on: text("ads_on").map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")),
        })
    }

    /// The profile is to open only with a proxy from now on; its settings follow. Noted as changed: the
    /// account hears of it also when they never do, and its newer copy does not take the lock off.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn lock(&self, name: &str) -> io::Result<()> {
        self.note(Some(name), "s")?;
        network::write_atomic(&self.root.join(name).join(network::LOCK), b"", false)
    }

    /// A free name like `name`, itself if it is free.
    pub fn free(&self, name: &str) -> io::Result<String> {
        (1..5000)
            .map(|n| if n == 1 { name.to_string() } else { format!("{}-{n}", name.chars().take(59).collect::<String>()) })
            .find(|n| !self.root.join(n).exists() && !crate::device_path(&self.root.join(n)))
            .ok_or_else(|| io::Error::other("There are too many profiles with that name."))
    }

    /// There while the copy of record `id` that comes from the account is to get a proxy lock: the
    /// profile it takes the place of was given a proxy here, and is set apart (`Sync::set_apart`).
    fn kept_lock(&self, id: &str) -> PathBuf {
        self.home().join(format!("lock-{id}"))
    }

    /// A record from the server: a new profile here, or the newer version of one. Its logins wait in
    /// the record until it is opened. `rename` gives a profile another name, with all that goes with
    /// it. Returns the name it has here.
    pub fn receive(&self, id: &str, held: &Held, text: &str, rename: &mut dyn FnMut(&str, &str) -> io::Result<()>) -> io::Result<String> {
        let got = Shared::from_json(text).ok_or_else(|| io::Error::other("not a profile"))?;
        let mine = self.find(id);
        let used = mine.is_some() && self.held(mine.as_deref()).is_none_or(|h| !h.waits || h.used);
        // A proxy given here that the account may not have yet is not taken off by a copy without one.
        let kept = self.kept_lock(id);
        let proxy_stays = !got.locked && mine.as_ref().map_or_else(|| kept.exists(), |m| self.root.join(m).join(network::LOCK).exists() && self.item(Some(m.clone())).settings);
        let mut name = got.name.clone();
        // On a disk that takes "Work" for "work", this profile's own folder is no other one's.
        let own = mine.as_ref().is_some_and(|m| m.eq_ignore_ascii_case(&name)) && !self.names().contains(&name);
        if crate::device_path(&self.root.join(&name)) {
            // No folder can have that name here: the one it was given before, or a free one.
            name = match &mine {
                Some(mine) => mine.clone(),
                None => self.free(&name)?,
            };
        } else if mine.as_ref() != Some(&name) && !own && self.root.join(&name).exists() {
            let free = self.free(&name)?;
            // The one that is on the server keeps its name; one that only this device knows gives way.
            if self.item(Some(name.clone())).version == 0 {
                rename(&name, &free)?;
                self.note(Some(&free), "s")?;
            } else {
                name = free;
            }
        }
        if let Some(mine) = mine.as_ref().filter(|mine| **mine != name) {
            rename(mine, &name)?;
        }
        // A new one is made out of sight, and there is a profile once all of it is there.
        let dir = if mine.is_some() { self.root.join(&name) } else { self.root.join(format!(".incoming-{id}")) };
        if mine.is_none() {
            self.step()?;
            trash(&dir);
            fs::create_dir_all(&dir)?;
        }
        self.fill(&dir, &got, json::parse(text).and_then(|t| t.get("ads_on")?.str().map(str::to_string)), proxy_stays)?;
        self.write(&dir.join(ID), id.as_bytes())?;
        // A name or a proxy that is only here is still to be sent.
        if name == got.name && !proxy_stays { self.unlink(&dir.join(CHANGED))? } else { self.jot(&dir.join(CHANGED), b"s")? }
        self.unlink(&dir.join(SENDING))?;
        self.hold(&dir, &Held { used, ..held.clone() })?; // last: until now the server's version still counts as not here
        if mine.is_none() {
            self.rename(&format!(".incoming-{id}"), &name)?;
        }
        self.unlink(&kept)?;
        Ok(name)
    }

    /// The settings of `got`, in place of whatever `dir` had. The lock comes first: from there on the
    /// profile cannot open without its proxy.
    fn fill(&self, dir: &Path, got: &Shared, ads_on: Option<String>, proxy_stays: bool) -> io::Result<()> {
        self.step()?;
        if got.locked || proxy_stays {
            network::write_atomic(&dir.join(network::LOCK), b"", false)?;
        }
        self.step()?;
        if proxy_stays {
        } else if got.proxy.is_on() || !got.locked {
            network::save(dir, &got.proxy)?;
        } else {
            network::forget(dir); // its proxy did not come along, so it stays locked
        }
        let put = |file: &str, value: Option<String>| value.map_or_else(|| self.unlink(&dir.join(file)), |v| self.jot(&dir.join(file), v.as_bytes()));
        if let Some(seed) = got.seed {
            self.jot(&dir.join("fp_seed"), &seed)?;
        }
        put("last_url", got.texts.get("last_url").filter(|u| share::origin_of(u).is_some()).cloned())?;
        put("zoom", got.texts.get("zoom").and_then(|z| zoom(z)))?;
        put("ads_on", ads_on)?;
        for file in crate::identity::FILES {
            put(file, got.texts.get(file).filter(|v| crate::identity::valid(file, v)).cloned())?;
        }
        put(super::App::PINNED, got.pinned.then(String::new))?;
        put(super::App::LITE, got.lite.then(String::new))
    }

    /// Take a profile's folder out of sight at once, so that half of one is never taken for a profile.
    /// `empty_trash` does the rest.
    pub fn discard(&self, name: Option<&str>) -> io::Result<()> {
        match name {
            Some(name) => self.rename(name, &format!(".gone-{}", account::random::<8>().iter().map(|b| format!("{b:02x}")).collect::<String>())),
            None => {
                for key in ["home", "search"] {
                    self.apply(key, None)?;
                }
                self.unlink(&self.dir(None).join(CHOSEN))?;
                self.unlink(&self.dir(None).join(MARKS))?;
                self.unlink(&self.dir(None).join(RECORD))
            }
        }
    }

    /// Also at every start: what a killed wisp left of profiles that came or went.
    pub fn empty_trash(&self) {
        for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            if entry.file_name().to_str().is_some_and(|n| n.starts_with(".gone-") || n.starts_with(".incoming-")) {
                trash(&entry.path());
            }
        }
    }

    // ---- profiles the user deleted, until the server knows ----

    pub fn removed(&self) -> BTreeMap<String, u64> {
        let text = fs::read_to_string(self.home().join("removed")).unwrap_or_default();
        text.lines().filter_map(|l| l.split_once(' ').and_then(|(id, v)| Some((id.to_string(), v.parse().ok()?)))).collect()
    }

    /// To add to it or take from it: one that cannot be read is not an empty one.
    fn removed_kept(&self) -> io::Result<BTreeMap<String, u64>> {
        network::read_kept(&self.home().join("removed"))?;
        Ok(self.removed())
    }

    fn set_removed(&self, all: &BTreeMap<String, u64>) -> io::Result<()> {
        let file = self.home().join("removed");
        if all.is_empty() {
            return self.unlink(&file);
        }
        self.write(&file, all.iter().map(|(id, v)| format!("{id} {v}\n")).collect::<String>().as_bytes())
    }

    /// The user is deleting `name` here. Call it before the folder goes.
    pub fn deleting(&self, name: &str) -> io::Result<()> {
        let item = self.item(Some(name.to_string()));
        // One on its way may have arrived.
        let version = item.version.max(item.sending.map_or(0, |(v, _)| v));
        if version == 0 {
            return Ok(());
        }
        let mut all = self.removed_kept()?;
        all.insert(item.id, version);
        self.set_removed(&all)
    }

    pub fn forgot(&self, id: &str) -> io::Result<()> {
        let mut all = self.removed_kept()?;
        if all.remove(id).is_some() { self.set_removed(&all) } else { Ok(()) }
    }

    /// The profile is new to the account of key `new`: another id, version 0. Its record is locked
    /// again for that, for what waits in it is nowhere else, nor are bookmarks that were not saved.
    /// False: it is one of these and cannot be opened with `old`. Then it stays as it is, counts as not saved, and opens again with the key it came with.
    fn renew(&self, name: Option<&str>, old: &Key, new: &Key) -> io::Result<bool> {
        let dir = self.dir(name);
        self.unlink(&dir.join(SENDING))?;
        let id = self.id_in(&dir);
        let held = self.held(name);
        match held.as_ref().map(|h| account::open_record(old, &id, h.version, &h.sealed)) {
            Some(Some(text)) => {
                let id = if name.is_some() { new_id() } else { id };
                self.hold_as(&dir, &Held { version: 0, sealed: account::seal_record(new, &id, 0, &text), ..held.unwrap() }, &id)?;
                if name.is_some() {
                    self.write(&dir.join(ID), id.as_bytes())?;
                }
            }
            Some(None) if held.is_some_and(|h| h.waits) || (name.is_none() && self.item(None).unsaved()) => {
                self.note(name, "s")?;
                return Ok(false);
            }
            // None, or damaged: the web view has the logins, so only what no wisp here understands is lost.
            _ => {
                self.unlink(&dir.join(RECORD))?;
                self.unlink(&dir.join(ID))?;
            }
        }
        Ok(true)
    }

    /// The account has another data key now (another account, or one made again, maybe under the same
    /// name): ids and versions from before mean nothing to it. Safe to run again after it was cut short.
    pub fn move_over(&self, old: &Key, new: &Key) -> io::Result<()> {
        for item in self.items() {
            let name = item.name.as_deref();
            // What opens with the new key belongs to it already.
            if !self.held(name).is_some_and(|h| account::open_record(new, &item.id, h.version, &h.sealed).is_some()) {
                self.renew(name, old, new)?;
            }
        }
        self.set_removed(&BTreeMap::new())
    }

    /// The profiles that may go from here once another device took over or the user logged out: the
    /// server has them as they are.
    pub fn safe(&self) -> Vec<String> {
        self.items().into_iter().filter(|i| !i.unsaved()).filter_map(|i| i.name).collect()
    }

    /// The titles of those with something the server does not have, or may not have.
    pub fn unsaved(&self) -> Vec<String> {
        self.items().into_iter().filter(Item::unsaved).map(Item::title).collect()
    }

    /// As `safe`, for the shared record: it goes if the server has it as it is.
    pub fn let_go(&self) -> io::Result<()> {
        if self.item(None).unsaved() { Ok(()) } else { self.discard(None) }
    }

    /// The device is not logged in any more. What it knows of the account goes with the last profile.
    pub fn clear(&self) -> io::Result<()> {
        self.discard(None)?;
        self.set_removed(&BTreeMap::new())
    }
}

/// A zoom in percent as this wisp keeps it, if it can show it.
fn zoom(percent: &str) -> Option<String> {
    percent.parse::<f64>().ok().map(|z| z / 100.0).filter(|z| (super::App::ZOOM_MIN..=super::App::ZOOM_MAX).contains(z)).map(|z| z.to_string())
}

fn trash(dir: &Path) {
    if dir.exists() {
        network::forget(dir); // the stored password too: it may live outside the folder
        let _ = fs::remove_dir_all(dir);
    }
}

fn new_id() -> String {
    account::random::<16>().iter().map(|b| format!("{b:02x}")).collect()
}

/// What is said about a record, and its id.
fn parse_head(line: &str) -> Option<(Held, String)> {
    let ["WSR1", version, mark, stage, id] = line.split(' ').collect::<Vec<_>>()[..] else { return None };
    Some((Held { version: version.parse().ok()?, mark: mark.to_string(), waits: stage.starts_with("waits"), used: stage == "waits-used", sealed: Vec::new() }, id.to_string()))
}

/// The first line of a record only: there may be hundreds, of megabytes each.
fn head(dir: &Path) -> Option<(Held, String)> {
    use io::Read;
    let mut start = Vec::new();
    fs::File::open(dir.join(RECORD)).ok()?.take(200).read_to_end(&mut start).ok()?;
    let end = start.iter().position(|b| *b == b'\n')?;
    parse_head(std::str::from_utf8(&start[..end]).ok()?)
}

// ---- what to do ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    Nothing,
    Fetch,
    /// It was deleted on another device.
    Remove,
    /// The server has an older one than this device: nothing of it is taken.
    Older,
}

/// `removed`: the version of it that was deleted here.
pub fn pull(item: Option<&Item>, removed: Option<u64>, remote: &Remote) -> Pull {
    let have = match (item, removed) {
        (Some(item), _) => item.version,
        (None, Some(version)) => version,
        (None, None) => 0,
    };
    match remote.version.cmp(&have) {
        std::cmp::Ordering::Equal => Pull::Nothing, // of one deleted here the server will hear
        std::cmp::Ordering::Less => if item.is_some() { Pull::Older } else { Pull::Nothing },
        std::cmp::Ordering::Greater => match (remote.gone, item) {
            (false, _) => Pull::Fetch,
            (true, Some(_)) => Pull::Remove,
            (true, None) => Pull::Nothing,
        },
    }
}

/// The version to send `item` as, if it is this device's turn.
pub fn push(item: &Item, remote: Option<&Remote>) -> Option<u64> {
    match remote {
        None => Some(1), // never sent, or the server lost it
        Some(r) => (r.version == item.version && !r.gone).then_some(item.version + 1),
    }
}

// ---- the sync -----------------------------------------------------------------------------------------

/// What a profile is now.
pub struct Now {
    pub local: Local,
    /// None: its web view has nothing that the record does not have.
    pub logins: Option<Logins>,
    pub held: Option<Held>,
}

/// The device a sync works on. The app answers from its own thread; the tests have folders only.
pub trait Desk {
    /// Do something with the account's files.
    fn files<T: Send + 'static>(&mut self, work: impl FnOnce(&Files) -> io::Result<T> + Send + 'static) -> Result<T, Fault>;
    /// Read a profile. `logins`: from its web view too. None: that cannot be done now.
    fn read(&mut self, name: &str, logins: bool) -> Result<Option<Now>, Fault>;
    /// Put a record from the server in place of what is here (`Files::receive`).
    fn receive(&mut self, id: String, held: Held, text: String) -> Result<(), Fault>;
    fn remove(&mut self, name: String) -> Result<(), Fault>;
    /// The server has all of it as it was read. `leaving`: it is to go from here, so that it is open
    /// is no reason to look at it again.
    fn clean(&mut self, id: String, leaving: bool) -> Result<(), Fault>;
    fn progress(&mut self, what: &'static str, done: usize, all: usize);
    /// What the server had is here.
    fn pulled(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Goal {
    /// Only whether another device wants to take over.
    Look,
    /// What was used since the last time.
    Quiet,
    /// Everything, awake profiles too.
    Full,
}

/// What the user knows the shared record as. No profile can have a name with spaces.
pub const SHARED: &str = "Bookmarks and settings";

/// A profile that could not be synced, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub name: String,
    pub why: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// Nothing was asked but the state, and this is the active device.
    Looked,
    Synced(Vec<Trouble>),
    /// The server said so, and has every profile it never had before, but for these.
    Replaced(Option<Other>, Vec<Trouble>),
}

pub struct Sync<'a, D: Desk> {
    pub session: Session<'a>,
    pub data: Key,
    pub desk: &'a mut D,
}

impl<D: Desk> Sync<'_, D> {
    pub fn run(&mut self, goal: Goal) -> Result<End, Fault> {
        // Again when something moved under it: a version, or the state itself.
        for _ in 0..5 {
            let (state, other) = self.session.state()?;
            let start = Instant::now();
            match state {
                State::Replaced => return self.last_words().map(|left| End::Replaced(other, left)),
                State::Active if goal == Goal::Look => return Ok(End::Looked),
                State::Active => {}
            }
            match self.round(goal) {
                Err(Fault::NotActive | Fault::Version(_)) => {}
                Err(why) => return Err(why),
                Ok(left) => {
                    if start.elapsed() < LONG || self.session.state()?.0 == State::Active {
                        return Ok(End::Synced(left));
                    }
                }
            }
        }
        Err(Fault::Other("The account keeps changing. Try again in a moment.".to_string()))
    }

    fn round(&mut self, goal: Goal) -> Result<Vec<Trouble>, Fault> {
        let list = self.session.records()?;
        let list: BTreeMap<&str, &Remote> = list.iter().map(|r| (r.id.as_str(), r)).collect();
        let mut left = Vec::new();
        let mut trouble = |item: Option<&Item>, why: &str| left.push(Trouble { name: item.cloned().map(Item::title).unwrap_or_default(), why: why.to_string() });

        // What the server has that is newer.
        let (items, removed) = self.desk.files(|f| Ok((f.items(), f.removed_kept()?)))?;
        let mine = |id: &str| items.iter().find(|i| i.id == id);
        let mut fetch = Vec::new();
        // No wisp deletes the shared record, and a server that keeps to its rules never has less of it
        // than it had. One that does is not believed: nothing is taken, sent or forgotten, or an older
        // copy would pass for a newer one from then on.
        let seen = mine(COMMON).map_or(0, |i| i.version);
        let back = list.get(COMMON).is_some_and(|r| r.gone) || (seen > 0 && list.get(COMMON).is_none_or(|r| r.version < seen));
        if back {
            self.desk.files(|f| if f.has_common() { f.note(None, "so") } else { Ok(()) })?;
            trouble(mine(COMMON), "The server no longer has the copy this device last saw, so nothing was changed.");
        }
        for (id, r) in &list {
            if back && *id == COMMON {
                continue;
            }
            match pull(mine(id), removed.get(*id).copied(), r) {
                Pull::Nothing => {}
                Pull::Fetch => fetch.push(*r),
                // Deleted elsewhere. What was never backed up goes up again instead, as a profile of its own.
                Pull::Remove => {
                    // As it is now: the ones before it took time, and the user goes on.
                    let there = id.to_string();
                    let now = self.desk.files(move |f| Ok(f.find(&there).map(|name| f.item(Some(name)))))?;
                    if let Some(item) = now
                        && !self.set_apart(Some(&item), None)?
                        && let Some(name) = item.name
                    {
                        self.desk.remove(name)?;
                    }
                }
                Pull::Older => trouble(mine(id), "The server has an older copy than this device, so nothing was taken from it."),
            }
        }
        let mut done = 0;
        for group in fetch.chunks(AT_ONCE) {
            let session = &self.session;
            let got: Vec<Result<Vec<u8>, Fault>> = std::thread::scope(|threads| {
                let all: Vec<_> = group.iter().map(|r| threads.spawn(|| session.get(&r.id))).collect();
                all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(Fault::Other("wisp could not read a profile.".to_string())))).collect()
            });
            for (r, bytes) in group.iter().zip(got) {
                done += 1;
                self.desk.progress("Getting", done, fetch.len());
                if let Some(why) = self.arrived(r, bytes?, mine(&r.id))? {
                    trouble(mine(&r.id), why);
                }
            }
        }

        self.desk.pulled();

        // What was deleted here.
        for (id, version) in removed {
            match list.get(id.as_str()) {
                Some(r) if !r.gone && r.version > version => {} // it is back, see above
                Some(r) if !r.gone => match self.session.delete(&id, r.version + 1) {
                    Ok(()) | Err(Fault::NotFound) => self.desk.files(move |f| f.forgot(&id))?,
                    Err(why) => return Err(why),
                },
                _ => self.desk.files(move |f| f.forgot(&id))?,
            }
        }

        // One the server does not know, not even as deleted, is new to it.
        let lost: Vec<Option<String>> = self.desk.files(|f| Ok(f.items()))?.into_iter().filter(|i| i.version > 0 && i.id != COMMON && !list.contains_key(i.id.as_str())).map(|i| i.name).collect();
        for name in lost {
            let data = self.data;
            self.desk.files(move |f| f.renew(name.as_deref(), &data, &data))?;
        }

        // What changed here.
        let mut send: Vec<(Item, u64, bool)> = Vec::new();
        for item in self.desk.files(|f| Ok(f.items()))?.into_iter().filter(|i| !(back && i.id == COMMON)) {
            let there = list.get(item.id.as_str()).copied();
            let lost = there.is_none();
            let look = item.changed() || lost || goal == Goal::Full;
            if let Some(version) = push(&item, there).filter(|_| look) {
                send.push((item, version, lost));
            }
        }
        for (n, (item, version, lost)) in send.iter().enumerate() {
            self.desk.progress("Sending", n + 1, send.len());
            if let Some(why) = self.send(item, *version, *lost, goal == Goal::Full)? {
                trouble(Some(item), &why);
            }
        }
        Ok(left)
    }

    /// A record as it should be now, and its mark. Err: why there is none, in words.
    fn now(&mut self, item: &Item, awake_too: bool) -> Result<Result<(String, String), &'static str>, Fault> {
        const UNREAD: &str = "Its logins could not be read.";
        let data = self.data;
        // One whose first answer got lost may have nothing sealed yet (`last_send`): that is no record.
        let open = |held: Option<&Held>| held.filter(|h| !h.sealed.is_empty()).map(|h| account::open_record(&data, &item.id, h.version, &h.sealed));
        let mut waits = item.waits;
        let text = match &item.name {
            None => self.desk.files(move |f| f.common_now(&data))?,
            Some(name) => {
                // As it is now: the user may have opened it, or signed in, since the list was made.
                let there = name.clone();
                let is = self.desk.files(move |f| Ok(f.item(Some(there))))?;
                waits = is.waits;
                let fresh = is.logins || is.version == 0 || (awake_too && is.awake);
                let Some(now) = self.desk.read(name, fresh && !waits)? else { return Ok(Err(UNREAD)) };
                // Another profile may have taken this name: it must not be sent as the one that had it.
                let there = name.clone();
                if self.desk.files(move |f| Ok(f.item(Some(there)).id))? != item.id {
                    return Ok(Err("It was renamed or deleted while it was read."));
                }
                if now.logins.as_ref().is_some_and(|l| l.cookies.len() > share::COOKIES_MAX) {
                    return Ok(Err("It has more than 5,000 cookies, the most an account takes. Clear some sites in it."));
                }
                let base = open(now.held.as_ref());
                if now.local.proxy.is_none() {
                    // Sent without it, a proxy the account does not have would be gone when this one is.
                    let there = name.clone();
                    let set = self.desk.files(move |f| Ok(network::settings(&f.root.join(there))))?;
                    if set.is_on() && !record::keeps_proxy(base.clone().flatten().as_deref(), &set) {
                        return Ok(Err("Its proxy password cannot be read now. Unlock your computer's password store."));
                    }
                }
                match base {
                    Some(None) => None,
                    base => record::merge(base.flatten().as_deref(), &now.local, now.logins.as_ref()),
                }
            }
        };
        let damaged = if waits { "Its logins wait here, and cannot be opened with this account's key." } else { "Its copy on this device is damaged." };
        Ok(text.and_then(|text| Some((record::mark(&text)?, text))).map(|(mark, text)| (text, mark)).ok_or(damaged))
    }

    /// Send `item` as `version`, unless the server has it like this already. Returns why not.
    fn send(&mut self, item: &Item, version: u64, lost: bool, awake_too: bool) -> Result<Option<String>, Fault> {
        let mut item = item.clone();
        if item.id.is_empty() {
            let name = item.name.clone();
            item.id = self.desk.files(move |f| f.id(name.as_deref()))?;
            if item.id.is_empty() {
                return Ok(None); // deleted or renamed since the list was made
            }
        }
        let (text, mark) = match self.now(&item, awake_too)? {
            Ok(now) => now,
            Err(why) => return Ok(Some(why.to_string())),
        };
        if item.version > 0 && mark == item.mark && !lost {
            self.desk.clean(item.id, false)?;
            return Ok(None);
        }
        let name = item.name.clone();
        let sealed = account::seal_record(&self.data, &item.id, version, &text);
        let too_big = |why: String| move |f: &Files| f.note(name.as_deref(), "b").map(|()| Some(why));
        if text.len() > account::UNPACKED_MAX {
            return self.desk.files(too_big("It holds over 32 MB, the most a backup may hold unpacked. Clear some sites in it.".to_string()));
        }
        if sealed.len() > account::RECORD_MAX {
            return self.desk.files(too_big("It is over 6 MB, the most the server takes. Clear some sites in it.".to_string()));
        }
        let (id, told) = (item.id.clone(), mark.clone());
        if !self.desk.files(move |f| f.sending(&id, version, &told))? {
            return Ok(None); // deleted since it was read, which is noted
        }
        match self.session.put(&item.id, version, &sealed) {
            Ok(()) => {}
            Err(Fault::TooBig(why)) => return self.desk.files(too_big(why)),
            // Nothing is wrong with this one: it goes when there is room.
            Err(Fault::Full(why)) => return Ok(Some(why)),
            Err(why) => return Err(why),
        }
        let (id, held) = (item.id.clone(), Held { version, mark, waits: item.waits, used: item.used, sealed });
        self.desk.files(move |f| f.took(&id, &held))?;
        self.desk.clean(item.id, false)?;
        Ok(None)
    }

    /// A newer version from the server. Returns why it was not taken, in words.
    fn arrived(&mut self, r: &Remote, sealed: Vec<u8>, mine: Option<&Item>) -> Result<Option<&'static str>, Fault> {
        let Some(text) = account::open_record(&self.data, &r.id, r.version, &sealed) else { return Ok(Some("The server's copy could not be opened, so nothing was taken from it.")) };
        let Some(mark) = record::mark(&text) else { return Ok(Some("The server's copy could not be read, so nothing was taken from it.")) };
        let id = r.id.clone();
        const DAMAGED: &str = "The server's copy is damaged, so nothing was taken from it.";
        if id == COMMON && !record::sound(&text, true) {
            return Ok(Some(DAMAGED));
        }
        if id == COMMON {
            let (held, data) = (Held { version: r.version, mark, waits: false, used: false, sealed }, self.data);
            self.desk.files(move |f| f.take_common(held, &text, &data))?;
            return Ok(None);
        }
        // As it is now, not as the list was before the download: the user may have signed in meanwhile.
        let there = id.clone();
        let now = match mine {
            Some(_) => self.desk.files(move |f| Ok(f.find(&there).map(|name| f.item(Some(name)))))?,
            None => None,
        };
        // None also when it was deleted meanwhile.
        let mine = now.as_ref();
        let held = Held { version: r.version, mark, waits: mine.is_some_and(|i| i.waits), used: mine.is_some_and(|i| i.used), sealed };
        if Shared::from_json(&text).is_none() {
            return Ok(Some("A newer wisp made this. Update wisp."));
        }
        if !record::sound(&text, false) {
            return Ok(Some(DAMAGED));
        }
        if let Some(item) = mine {
            // This device's own, whose answer got lost. What the user did since is still to be sent.
            if item.sending.as_ref().is_some_and(|(version, tried)| *version == held.version && tried.contains(&held.mark)) {
                self.desk.files(move |f| f.took(&id, &held))?;
                return Ok(None);
            }
            if item.changed() && self.now(item, true)?.is_ok_and(|(_, now)| now == held.mark) {
                let taken = id.clone();
                self.desk.files(move |f| f.took(&taken, &held))?;
                self.desk.clean(id, false)?;
                return Ok(None);
            }
            self.set_apart(Some(item), Some(&text))?;
        }
        self.desk.receive(id.clone(), Held { waits: true, ..held }, text)?;
        self.desk.files(move |f| f.forgot(&id))?;
        Ok(None)
    }

    /// The account is about to replace or delete a profile whose sign-ins or saved data changed here since
    /// its last backup: it gets a new id, so that both stay (`receive` gives one of them another name).
    /// `theirs`: what comes, and what is signed in like that already is nothing to keep. A change of
    /// settings alone does not set it apart: a proxy given here stays on the profile (`Files::receive`).
    fn set_apart(&mut self, item: Option<&Item>, theirs: Option<&str>) -> Result<bool, Fault> {
        // One with version 0 was never backed up, but maybe for an answer that got lost.
        let Some(item) = item.filter(|i| i.name.is_some() && (i.version == 0 || i.logins || i.awake)) else { return Ok(false) };
        let signed_in = |text: &str| Shared::from_json(text).map(|s| (s.cookies, s.storage));
        if let Ok((text, mark)) = self.now(item, true)? {
            // It did arrive, and nothing was done here since.
            if item.version == 0 && item.sending.as_ref().is_some_and(|(_, tried)| tried[..] == [mark]) {
                return Ok(false);
            }
            let (name, data, id) = (item.name.clone(), self.data, item.id.clone());
            let base = self.desk.files(move |f| Ok(f.held(name.as_deref()).and_then(|h| account::open_record(&data, &id, h.version, &h.sealed))))?;
            let mine = signed_in(&text);
            if mine == base.as_deref().and_then(signed_in) || theirs.is_some_and(|t| mine == signed_in(t)) {
                return Ok(false);
            }
        }
        let (name, data, id) = (item.name.clone(), self.data, item.id.clone());
        // The one that comes in its place must not go without the proxy that this device gave it: noted
        // before anything moves, for the taking in can fail, or wisp end, at any step from here.
        let open = theirs.and_then(Shared::from_json).is_some_and(|s| !s.locked);
        self.desk.files(move |f| {
            if open && network::locked(&f.dir(name.as_deref())) {
                f.write(&f.kept_lock(&id), b"")?;
            }
            f.renew(name.as_deref(), &data, &data)?;
            f.note(name.as_deref(), "s")
        })?;
        Ok(true)
    }

    /// Another device took over. The server still takes profiles it never had. Every other one that is
    /// not there as it is here stays on this device, and is named.
    fn last_words(&mut self) -> Result<Vec<Trouble>, Fault> {
        let mut left = Vec::new();
        for item in self.desk.files(|f| Ok(f.items()))? {
            // As it is now: the user goes on while the ones before it are sent. One that was renamed
            // or deleted meanwhile is noted as changed under its new name, or as deleted.
            let name = item.name.clone();
            let Some(item) = self.desk.files(move |f| Ok(f.dir(name.as_deref()).is_dir().then(|| f.item(name))))? else { continue };
            let why = if item.older {
                Some("The server no longer had the copy this device last saw.".to_string())
            } else if item.version == 0 {
                self.last_send(&item)?
            } else if item.big {
                Some("It was too big to back up.".to_string())
            } else if !item.changed() && !item.awake {
                None
            } else {
                match self.now(&item, true)? {
                    Ok((_, mark)) if mark == item.mark => None,
                    Ok(_) => Some("It changed here after its last backup. Log in here again to save that.".to_string()),
                    Err(why) => Some(why.to_string()),
                }
            };
            match why {
                Some(why) => left.push(Trouble { name: item.title(), why }),
                None => {
                    // By its id as it is now: one that was never sent got it just now. What the user did
                    // since it was read stays noted, and keeps it here.
                    let id = match item.name {
                        Some(name) => self.desk.files(move |f| Ok(f.item(Some(name)).id))?,
                        None => item.id,
                    };
                    if !id.is_empty() {
                        self.desk.clean(id, true)?;
                    }
                }
            }
        }
        Ok(left)
    }

    /// Send a profile that the server never had, as far as this device knows. Returns why it is not there.
    fn last_send(&mut self, item: &Item) -> Result<Option<String>, Fault> {
        const REFUSED: &str = "The server has another version of it, so this one is only here.";
        match self.send(item, 1, false, true) {
            // The server has one with this id. Only when all that was ever sent is what is here now, that
            // is this one, and just the answer was lost. A profile's id is its own; the bookmarks have
            // the same one on every device.
            Err(Fault::NotActive) if item.name.is_some() && item.sending.is_some() => {
                let (name, data) = (item.name.clone(), self.data);
                self.desk.files(move |f| {
                    let now = f.item(name.clone());
                    let Some((1, tried)) = now.sending.filter(|(_, tried)| tried.len() == 1) else { return Ok(Some(REFUSED.to_string())) };
                    let mut held = f.held(name.as_deref()).unwrap_or(Held { version: 0, mark: String::new(), waits: false, used: false, sealed: Vec::new() });
                    // What waits, or is not known here, is in it: locked anew for the version it is now.
                    if let Some(text) = account::open_record(&data, &now.id, held.version, &held.sealed) {
                        held.sealed = account::seal_record(&data, &now.id, 1, &text);
                    }
                    f.took(&now.id, &Held { version: 1, mark: tried[0].clone(), ..held }).map(|()| None)
                })
            }
            Err(Fault::NotActive | Fault::Version(_)) => Ok(Some(REFUSED.to_string())),
            sent => sent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        account::Wire,
        network::{Kind, Proxy},
        share::Cookie,
    };
    use std::sync::{Arc, Mutex, atomic::{AtomicI64, AtomicU32, Ordering::SeqCst}};

    // ---- a server that keeps to the rules of site/worker/account.js, and can be made to fail ----

    #[derive(Default)]
    struct Kept {
        /// Session and state, newest last.
        sessions: Vec<(String, &'static str)>,
        records: BTreeMap<String, (u64, Vec<u8>, bool)>,
        puts: usize,
    }

    type Say = Result<(u16, Vec<u8>), String>;
    /// What to answer instead, for a method and path. None: the truth.
    type Lie = Box<dyn Fn(&str, &str) -> Option<Say> + Send + std::marker::Sync>;

    #[derive(Default)]
    struct Fake {
        kept: Mutex<Kept>,
        lie: Mutex<Option<Lie>>,
        fuse: Mutex<Option<Arc<AtomicI64>>>,
    }

    impl Fake {
        fn login(&self, token: &str, state: &'static str) {
            self.kept.lock().unwrap().sessions.push((token.to_string(), state));
        }
        fn set(&self, token: &str, state: &'static str) {
            self.kept.lock().unwrap().sessions.iter_mut().find(|(t, _)| t == token).unwrap().1 = state;
        }
        fn lie(&self, lie: impl Fn(&str, &str) -> Option<Say> + Send + std::marker::Sync + 'static) {
            *self.lie.lock().unwrap() = Some(Box::new(lie));
        }
        fn honest(&self) {
            *self.lie.lock().unwrap() = None;
        }
        fn alive(&self) -> Vec<String> {
            self.kept.lock().unwrap().records.iter().filter(|(_, r)| !r.2).map(|(id, _)| id.clone()).collect()
        }
        fn killed(&self) -> bool {
            self.fuse.lock().unwrap().as_ref().is_some_and(|f| f.fetch_sub(1, SeqCst) <= 0)
        }
        fn answer(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String, Vec<u8>) {
            let head = |name: &str| headers.iter().find(|(n, _)| *n == name).map_or("", |(_, v)| *v);
            let mut kept = self.kept.lock().unwrap();
            let token = head("Authorization").trim_start_matches("Bearer ").to_string();
            let said = |status, text: &str| (status, text.to_string(), Vec::new());
            let Some(state) = kept.sessions.iter().find(|(t, _)| *t == token).map(|(_, s)| *s) else { return said(401, r#"{"error":"Log in again."}"#) };
            let works = state == "active";
            // Replaced, and the password was changed since: the server takes nothing more, and tells only a PUT so.
            let (shut, state) = (state == "shut", if state == "shut" { "replaced" } else { state });
            let version: u64 = head("X-Wisp-Version").parse().unwrap_or(0);
            match (method, path) {
                ("GET", "/state") => said(200, &format!(r#"{{"state":"{state}","other":{}}}"#, if state == "active" { "null" } else { r#"{"device":"iPhone","at":5}"# })),
                ("POST", "/release") => {
                    if works {
                        kept.sessions.iter_mut().find(|(t, _)| *t == token).unwrap().1 = "out";
                    }
                    said(200, "{}")
                }
                ("GET", "/records") if works => {
                    let all: Vec<String> = kept.records.iter().map(|(id, (v, b, gone))| format!(r#"{{"id":"{id}","version":{v},"size":{},"at":1,"gone":{gone}}}"#, b.len())).collect();
                    said(200, &format!(r#"{{"records":[{}]}}"#, all.join(",")))
                }
                _ => {
                    let id = path.strip_prefix("/records/").unwrap().to_string();
                    let old = kept.records.get(&id).cloned();
                    let have = old.as_ref().map_or(0, |o| o.0);
                    if shut && method == "PUT" {
                        return said(409, r#"{"error":"The password was changed. Log in again to save this.","version":0}"#);
                    }
                    if !works && !(method == "PUT" && state == "replaced" && old.is_none()) {
                        return said(403, r#"{"error":"You logged in on another device.","state":"replaced"}"#);
                    }
                    match method {
                        "GET" => match old {
                            Some((_, bytes, false)) => (200, String::new(), bytes),
                            _ => said(404, r#"{"error":"Not found"}"#),
                        },
                        _ if version != have + 1 => said(409, &format!(r#"{{"error":"Another version was saved first.","version":{have}}}"#)),
                        "PUT" => {
                            kept.puts += 1;
                            kept.records.insert(id, (version, body.to_vec(), false));
                            said(200, &format!(r#"{{"version":{version}}}"#))
                        }
                        _ => {
                            kept.records.insert(id, (version, Vec::new(), true));
                            said(200, &format!(r#"{{"version":{version}}}"#))
                        }
                    }
                }
            }
        }
    }

    impl Wire for Fake {
        fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], _: usize) -> Say {
            if self.killed() {
                return Err("killed".into());
            }
            if let Some(said) = self.lie.lock().unwrap().as_ref().and_then(|lie| lie(method, path)) {
                return said;
            }
            let (status, text, bytes) = self.answer(method, path, headers, body);
            // The request arrived, and wisp was killed before the answer came.
            if self.killed() {
                return Err("killed".into());
            }
            Ok((status, if bytes.is_empty() { text.into_bytes() } else { bytes }))
        }
    }

    // ---- a device of folders ----

    /// The web view of a profile is one file here: the value of its only cookie.
    const WEB: &str = "web";

    struct Device {
        files: Files,
        token: String,
        data: Key,
        /// Names that have no answer when they are read.
        mute: Vec<String>,
        /// What happens while the profile of this name is read, once: the user or the server goes on.
        meanwhile: Option<(String, Meanwhile)>,
        /// This one is deleted after it was read, just before its record is noted as sent.
        gone_after_read: Option<String>,
        countdown: u32,
        /// Profiles with an open page.
        live: std::collections::BTreeSet<String>,
        /// The password store gives no proxy password now.
        no_passwords: bool,
        /// As the app: changed since it was last read, so not to be counted as saved.
        touched: Arc<Mutex<std::collections::BTreeSet<String>>>,
    }

    type Meanwhile = Box<dyn FnOnce(&Device)>;

    impl Drop for Device {
        fn drop(&mut self) {
            for name in self.files.names() {
                network::forget(&self.files.root.join(name));
            }
            let _ = fs::remove_dir_all(&self.files.root);
        }
    }

    fn io_fault(e: io::Error) -> Fault {
        Fault::Other(e.to_string())
    }

    impl Desk for Device {
        fn files<T: Send + 'static>(&mut self, work: impl FnOnce(&Files) -> io::Result<T> + Send + 'static) -> Result<T, Fault> {
            if self.countdown > 0 {
                self.countdown -= 1;
                if self.countdown == 0 {
                    let name = self.gone_after_read.take().unwrap();
                    self.files.deleting(&name).map_err(io_fault)?;
                    self.files.discard(Some(&name)).map_err(io_fault)?;
                }
            }
            work(&self.files).map_err(io_fault)
        }
        fn read(&mut self, name: &str, logins: bool) -> Result<Option<Now>, Fault> {
            if let Some((_, happens)) = self.meanwhile.take_if(|(at, _)| at == name) {
                happens(self);
            }
            if self.mute.iter().any(|m| m == name) || !self.files.root.join(name).is_dir() {
                return Ok(None);
            }
            self.touched.lock().unwrap().remove(name);
            // The next look at the files checks its id; the one after that is `sending`.
            if self.gone_after_read.as_deref() == Some(name) {
                self.countdown = 2;
            }
            let web = fs::read_to_string(self.files.root.join(name).join(WEB)).ok();
            // "many": a web view with more cookies than one.
            let count = |v: &str| v.strip_prefix("many ").and_then(|n| n.parse().ok()).unwrap_or(1);
            let cookie = |v: &str, n: usize| Cookie { name: if n == 0 { "sid".into() } else { format!("c{n}") }, value: v.into(), domain: "example.com".into(), path: "/".into(), ..Cookie::default() };
            // More than a cookie holds is what a site saved.
            let big = web.as_ref().filter(|v| v.len() > 4000);
            let storage: share::Storage = big.iter().map(|v| ("https://example.com".to_string(), vec![("k".to_string(), v.to_string())])).collect();
            let cookies = web.iter().flat_map(|v| (0..count(v)).map(|n| cookie(if v.len() > 4000 { "big" } else { v }, n))).collect();
            let mut local = self.files.local(name).map_err(io_fault)?;
            if self.no_passwords && network::settings(&self.files.root.join(name)).is_on() {
                local.proxy = None;
            }
            Ok(Some(Now { local, logins: logins.then(|| Logins { cookies, storage, ..Logins::default() }), held: self.files.held(Some(name)) }))
        }
        fn receive(&mut self, id: String, held: Held, text: String) -> Result<(), Fault> {
            let files = self.files.clone();
            self.files.receive(&id, &held, &text, &mut |old, new| files.rename(old, new)).map(drop).map_err(io_fault)
        }
        fn remove(&mut self, name: String) -> Result<(), Fault> {
            self.files.discard(Some(&name)).map_err(io_fault)?;
            self.files.empty_trash();
            Ok(())
        }
        fn clean(&mut self, id: String, leaving: bool) -> Result<(), Fault> {
            let name = self.files.find(&id);
            let changed = name.as_ref().is_some_and(|n| self.touched.lock().unwrap().contains(n));
            let awake = !leaving && name.is_some_and(|n| self.live.contains(&n));
            if changed { Ok(()) } else { self.files.clean(&id, awake).map_err(io_fault) }
        }
        fn progress(&mut self, what: &'static str, _: usize, _: usize) {
            if let Some((_, happens)) = self.meanwhile.take_if(|(at, _)| at == what) {
                happens(self);
            }
        }
        fn pulled(&mut self) {}
    }

    impl Device {
        fn new(token: &str, data: Key) -> Device {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let root = std::env::temp_dir().join(format!("wisp-sync-{}-{}", std::process::id(), NEXT.fetch_add(1, SeqCst)));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join(DIR)).unwrap();
            Device { files: Files::new(&root), token: format!("{token:_<43}"), data, mute: Vec::new(), meanwhile: None, gone_after_read: None, countdown: 0, no_passwords: false, touched: Arc::default(), live: Default::default() }
        }
        fn with(self, wire: &Fake, state: &'static str) -> Device {
            wire.login(&self.token, state);
            self
        }
        /// The user signs in somewhere in this profile, which is made if it is new.
        fn sign_in(&self, name: &str, value: &str) {
            let dir = self.files.root.join(name);
            fs::create_dir_all(&dir).unwrap();
            self.open(name);
            fs::write(dir.join(WEB), value).unwrap();
            self.files.note(Some(name), "l").unwrap();
            self.touched.lock().unwrap().insert(name.to_string());
        }
        /// What a record signs in with.
        fn signed_in(&self, id: &str, held: &Held) -> String {
            let p = Shared::from_json(&account::open_record(&self.data, id, held.version, &held.sealed).unwrap()).unwrap();
            let value = p.cookies[0].value.clone();
            if value == "big" { p.storage[0].1[0].1.clone() } else { value }
        }
        /// As the app does at the first opening: what waits goes into the web view.
        fn open(&self, name: &str) {
            if let Some(held) = self.files.held(Some(name)).filter(|h| h.waits) {
                let id = self.files.item(Some(name.into())).id;
                fs::write(self.files.root.join(name).join(WEB), self.signed_in(&id, &held)).unwrap();
                self.files.placed(name).unwrap();
            }
        }
        /// Where the profile is signed in, whether it was opened already or not.
        fn login(&self, name: &str) -> String {
            let item = self.files.item(Some(name.into()));
            match self.files.held(Some(name)).filter(|h| h.waits) {
                Some(held) => self.signed_in(&item.id, &held),
                None => fs::read_to_string(self.files.root.join(name).join(WEB)).unwrap(),
            }
        }
        fn all(&self) -> Vec<(String, String)> {
            self.files.names().into_iter().map(|n| (n.clone(), self.login(&n))).collect()
        }
        fn sync(&mut self, wire: &dyn Wire, goal: Goal) -> Result<End, Fault> {
            let (token, data) = (self.token.clone(), self.data);
            Sync { session: Session { wire, user: "someone", token: &token }, data, desk: self }.run(goal)
        }
        /// What the app does once the server said "replaced": what is safe there goes from here.
        fn leave(&mut self) -> Result<(), Fault> {
            for name in self.files.safe() {
                self.remove(name)?;
            }
            self.files.let_go().map_err(io_fault)
        }
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn proxy() -> Proxy {
        Proxy { kind: Kind::Socks5, host: "proxy.example".into(), port: 1080, user: "u".into(), pass: "p".into() }
    }

    fn synced(end: Result<End, Fault>) {
        assert_eq!(end, Ok(End::Synced(vec![])));
    }

    // ---- decisions ----

    fn remote(version: u64, gone: bool) -> Remote {
        Remote { id: "x".into(), version, gone }
    }
    fn item(version: u64) -> Item {
        Item { name: Some("a".into()), id: "x".into(), version, ..Item::default() }
    }

    #[test]
    fn what_to_take_from_the_server() {
        assert_eq!(pull(None, None, &remote(1, false)), Pull::Fetch);
        assert_eq!(pull(None, None, &remote(4, true)), Pull::Nothing, "deleted before it was ever here");
        assert_eq!(pull(Some(&item(1)), None, &remote(2, false)), Pull::Fetch);
        assert_eq!(pull(Some(&item(2)), None, &remote(2, false)), Pull::Nothing);
        assert_eq!(pull(Some(&item(0)), None, &remote(1, false)), Pull::Fetch, "an answer got lost");
        assert_eq!(pull(Some(&item(2)), None, &remote(3, true)), Pull::Remove);
        assert_eq!(pull(Some(&item(3)), None, &remote(3, true)), Pull::Nothing, "only a newer version removes anything");
        assert_eq!(pull(Some(&item(3)), None, &remote(2, true)), Pull::Older);
        assert_eq!(pull(Some(&item(3)), None, &remote(2, false)), Pull::Older);
        assert_eq!(pull(None, Some(3), &remote(3, false)), Pull::Nothing, "deleted here: the server will hear of it");
        assert_eq!(pull(None, Some(3), &remote(4, false)), Pull::Fetch, "changed elsewhere since: the server's version wins");
        assert_eq!(pull(None, Some(3), &remote(4, true)), Pull::Nothing);
    }

    #[test]
    fn what_to_send_and_as_which_version() {
        assert_eq!(push(&item(0), None), Some(1));
        assert_eq!(push(&item(2), Some(&remote(2, false))), Some(3));
        assert_eq!(push(&item(2), None), Some(1), "the server lost it");
        for (have, there) in [(0, 1), (1, 2), (3, 2)] {
            assert_eq!(push(&item(have), Some(&remote(there, false))), None, "{have} {there}");
        }
        assert_eq!(push(&item(3), Some(&remote(3, true))), None);
    }

    // ---- syncs ----

    #[test]
    fn profiles_go_from_one_device_to_the_next_signed_in() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w1");
        a.sign_in("shop", "s1");
        network::save(&a.files.root.join("shop"), &proxy()).unwrap();
        fs::write(a.files.root.join("shop").join("pinned"), "").unwrap();
        synced(a.sync(&wire, Goal::Quiet));
        assert_eq!(wire.alive().len(), 2);
        let puts = wire.kept.lock().unwrap().puts;
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(wire.kept.lock().unwrap().puts, puts, "nothing changed, nothing sent");

        a.sign_in("work", "w2");
        synced(a.sync(&wire, Goal::Full)); // "Back up"
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        assert!(matches!(a.sync(&wire, Goal::Look), Ok(End::Replaced(Some(_), t)) if t.is_empty()));
        a.leave().unwrap();
        assert!(a.all().is_empty());
        synced(b.sync(&wire, Goal::Full));
        assert_eq!(b.all(), pairs(&[("shop", "s1"), ("work", "w2")]));
        let shop = b.files.root.join("shop");
        assert!(shop.join(network::LOCK).exists() && shop.join("pinned").exists());
        assert!(network::load_checked(&shop).unwrap() == proxy(), "its proxy, with the password");
        assert!(b.files.items().iter().all(|i| i.waits && !i.changed()), "the logins wait until each is opened");
        b.open("work");
        synced(b.sync(&wire, Goal::Full));
        assert_eq!(wire.kept.lock().unwrap().puts, puts + 1);
    }

    #[test]
    fn rename_settings_delete_and_a_new_profile_are_synced() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        for name in ["one", "two", "three"] {
            a.sign_in(name, name);
        }
        synced(a.sync(&wire, Goal::Quiet));
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        b.files.rename("one", "uno").unwrap();
        b.files.note(Some("uno"), "s").unwrap();
        network::save(&b.files.root.join("two"), &proxy()).unwrap();
        b.files.note(Some("two"), "s").unwrap();
        b.files.deleting("three").unwrap();
        b.remove("three".into()).unwrap();
        b.sign_in("four", "4");
        synced(b.sync(&wire, Goal::Quiet));
        assert!(b.files.removed().is_empty());
        assert_eq!(b.all(), pairs(&[("four", "4"), ("two", "two"), ("uno", "one")]), "never opened here, and still with their logins");
        synced(a.sync(&wire, Goal::Quiet));
        assert_eq!(a.all(), pairs(&[("four", "4"), ("two", "two"), ("uno", "one")]));
        let used = |name: &str| a.files.item(Some(name.into())).used;
        assert!(used("uno") && !used("four"), "what was open here before must not mix with what came");
        assert!(network::load_checked(&a.files.root.join("two")).unwrap() == proxy());
        // And back to no proxy: the user turned it off, so it is off everywhere.
        network::save(&a.files.root.join("two"), &Proxy::default()).unwrap();
        a.files.note(Some("two"), "s").unwrap();
        synced(a.sync(&wire, Goal::Quiet));
        synced(b.sync(&wire, Goal::Quiet));
        assert!(!b.files.root.join("two").join(network::LOCK).exists());
    }

    #[test]
    fn the_same_name_on_both_sides_keeps_both() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "from a");
        a.sign_in("work-2", "second");
        synced(a.sync(&wire, Goal::Quiet));
        let mut b = Device::new("b", data).with(&wire, "active");
        b.sign_in("work", "from b");
        synced(b.sync(&wire, Goal::Full));
        let mut logins: Vec<String> = b.all().into_iter().map(|(_, v)| v).collect();
        logins.sort();
        assert_eq!(logins, ["from a", "from b", "second"]);
        assert_eq!(b.login("work"), "from a", "the one on the server keeps its name");
        assert_eq!(wire.alive().len(), 3);
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(a.all(), b.all());
    }

    /// Windows keeps these names for devices; a profile can have one, also one made on another computer.
    #[test]
    fn a_profile_named_as_windows_names_a_device_arrives_like_any_other() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        // One made on a computer where the name is like any other: its folder here has another, its record that one.
        a.sign_in("old", "x");
        synced(a.sync(&wire, Goal::Quiet));
        let item = a.files.item(Some("old".into()));
        let held = a.files.held(Some("old")).unwrap();
        let text = Shared::from_json(&account::open_record(&data, &item.id, held.version, &held.sealed).unwrap()).unwrap();
        let text = Shared { name: "nul".into(), ..text }.to_json();
        let b = Device::new("b", data);
        let name = b.files.receive(&item.id, &held, &text, &mut |_, _| panic!("nothing to rename")).unwrap();
        assert_eq!(name, if cfg!(windows) { "nul-2" } else { "nul" });
        assert!(b.files.root.join(&name).join(CHANGED).exists() == cfg!(windows), "the account is not told its name here");
        // The newer version of it stays the same profile.
        assert_eq!(b.files.receive(&item.id, &held, &text, &mut |_, _| panic!("renamed again")).unwrap(), name);
    }

    #[test]
    fn hundreds_of_profiles_arrive() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        for n in 0..300 {
            a.sign_in(&format!("p{n:03}"), &n.to_string());
        }
        synced(a.sync(&wire, Goal::Quiet));
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        assert_eq!((b.all().len(), wire.alive().len()), (300, 300));
        assert_eq!(a.all(), b.all());
    }

    #[test]
    fn the_record_of_what_belongs_to_no_profile_is_passed_on_untouched() {
        let (wire, data) = (Fake::default(), account::random());
        let text = r#"{"wisp":"1","bookmarks":[["https://a.example","A"]],"home":"https://h.example","new thing":12345678901234567890}"#;
        wire.kept.lock().unwrap().records.insert(COMMON.into(), (4, account::seal_record(&data, COMMON, 4, text), false));
        let mut a = Device::new("a", data).with(&wire, "active");
        synced(a.sync(&wire, Goal::Full));
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(wire.kept.lock().unwrap().puts, 0);
        // Another account takes it over.
        let (other, new) = (Fake::default(), account::random());
        other.login(&a.token, "active");
        a.files.move_over(&data, &new).unwrap();
        a.data = new;
        synced(a.sync(&other, Goal::Quiet));
        let there = other.kept.lock().unwrap().records[COMMON].clone();
        assert_eq!(account::open_record(&new, COMMON, 1, &there.1).unwrap(), text);
    }

    /// A record that does not hold what a record holds is not taken: what is here stays, proxy lock too.
    fn marks(d: &Device) -> Vec<String> {
        d.files.bookmarks(Some(&d.data)).into_iter().map(|p| p.1).collect()
    }

    fn mark(d: &Device, titles: &[&str]) {
        let pages: Vec<Page> = titles.iter().map(|t| (format!("https://{t}.example/"), t.to_string())).collect();
        d.files.set_bookmarks(&pages).unwrap();
    }

    #[test]
    fn the_start_page_and_search_engine_go_with_the_account() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.files.choose("home", "https://h.example").unwrap();
        a.files.choose("search", "google").unwrap();
        synced(a.sync(&wire, Goal::Full));
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        assert_eq!((b.files.start_page().as_deref(), b.files.google()), (Some("https://h.example"), true));
        // Taken away and changed there, both arrive here.
        b.files.choose("home", "").unwrap();
        b.files.choose("search", "duckduckgo").unwrap();
        synced(b.sync(&wire, Goal::Full));
        wire.set(&b.token, "replaced");
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        assert_eq!((a.files.start_page(), a.files.google()), (None, false));
        // Logged out, they go with the bookmarks.
        a.files.choose("search", "google").unwrap();
        synced(a.sync(&wire, Goal::Full));
        a.files.let_go().unwrap();
        assert!(!a.files.google() && !a.files.has_common());
    }

    #[test]
    fn bookmarks_go_from_one_device_to_the_next_and_changes_on_both_sides_are_kept() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        synced(a.sync(&wire, Goal::Full));
        assert!(wire.alive().is_empty(), "nothing to keep, so no record");
        mark(&a, &["one", "two"]);
        assert_eq!(a.files.unsaved(), [SHARED]);
        synced(a.sync(&wire, Goal::Quiet));
        assert!(a.files.unsaved().is_empty());
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        assert_eq!(marks(&b), ["one", "two"]);
        // Changed here and not backed up, and changed over there.
        mark(&a, &["three", "one", "two"]);
        mark(&b, &["one"]);
        synced(b.sync(&wire, Goal::Quiet));
        wire.set(&b.token, "replaced");
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(marks(&a), ["one", "three"], "two went over there, three came here");
        synced(a.sync(&wire, Goal::Full));
        assert!(a.files.unsaved().is_empty());
        let puts = wire.kept.lock().unwrap().puts;
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(wire.kept.lock().unwrap().puts, puts, "nothing more to say");
    }

    #[test]
    fn a_bookmark_made_while_the_others_are_on_their_way_is_sent_later() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        mark(&a, &["one"]);
        a.meanwhile = Some(("Sending".into(), Box::new(|a| mark(a, &["two", "one"]))));
        synced(a.sync(&wire, Goal::Quiet));
        synced(a.sync(&wire, Goal::Quiet));
        assert!(a.files.unsaved().is_empty());
        let there = wire.kept.lock().unwrap().records[COMMON].clone();
        let text = account::open_record(&data, COMMON, there.0, &there.1).unwrap();
        assert_eq!(record::bookmarks(&text).len(), 2, "{text}");
    }

    #[test]
    fn a_broken_record_takes_nothing_from_this_device() {
        const GOOD: &str = r#""cookies":[["sid","theirs","example.com","/","0",""]]"#;
        let whole = format!(r#"{{"wisp":"1","name":"work",{GOOD}}}"#);
        let mut bad: Vec<String> = [
            r#"{"wisp":"1","name":"work","cookies":"none"}"#,
            r#"{"wisp":"1","name":"work","cookies":{}}"#,
            r#"{"wisp":"1","name":"work","cookies":null}"#,
            r#"{"wisp":"1","name":"work","cookies":[1,2,3]}"#,
            r#"{"wisp":"1","name":"work","cookies":[["sid",1,"example.com","/",0,""]]}"#,
            r#"{"wisp":"1","name":"work","storage":"x"}"#,
            r#"{"wisp":"1","name":"work","storage":[7]}"#,
            r#"{"wisp":"1","name":"work","flags":["lock"]}"#,
            r#"{"wisp":"1","name":7}"#,
            r#"{"wisp":"1"}"#,
        ].map(str::to_string).to_vec();
        bad.push(whole[..whole.len() - 9].to_string());
        bad.push(format!(r#"{{"wisp":"1","name":"work","x":{}}}"#, "[".repeat(100_000)));
        for text in bad {
            let (wire, data) = (Fake::default(), account::random());
            let mut a = Device::new("a", data).with(&wire, "active");
            a.sign_in("work", "mine");
            network::save(&a.files.root.join("work"), &proxy()).unwrap();
            a.files.note(Some("work"), "s").unwrap();
            synced(a.sync(&wire, Goal::Quiet));
            let id = a.files.item(Some("work".into())).id;
            let version = a.files.item(Some("work".into())).version + 1;
            wire.kept.lock().unwrap().records.insert(id.clone(), (version, account::seal_record(&data, &id, version, &text), false));
            let End::Synced(troubles) = a.sync(&wire, Goal::Quiet).unwrap() else { panic!("{text}") };
            let start: String = text.chars().take(90).collect();
            assert_eq!(troubles.len(), 1, "{start}");
            assert_eq!(a.files.names(), ["work"], "{start}");
            assert_eq!(a.login("work"), "mine", "{start}");
            assert!(network::locked(&a.files.root.join("work")) && network::settings(&a.files.root.join("work")).is_on(), "{start}");
        }
    }

    // ---- never lose or leak ----

    /// Everything a server, or something in front of it, can say besides the truth.
    fn bad_answers() -> Vec<Say> {
        let good = r#"{"state":"replaced","other":{"device":"iPhone","at":5}}"#;
        let mut all: Vec<Say> = [201, 202, 203, 204, 206, 299, 302, 401, 403, 404, 409, 413, 429, 500, 502, 503].into_iter().flat_map(|status| [Ok((status, br#"{"error":"No."}"#.to_vec())), Ok((status, good.as_bytes().to_vec())), Ok((status, b"<html>".to_vec()))]).collect();
        all.extend((0..good.len()).map(|n| Ok((200, good.as_bytes()[..n].to_vec()))));
        all.extend(["<html><body>replaced</body></html>", "{}", "[]", r#"{"records":[]"#, r#"{"state":"gone"}"#].map(|t| Ok((200, t.as_bytes().to_vec()))));
        all.push(Err("The server did not answer in time.".into()));
        all
    }

    #[test]
    fn no_answer_but_replaced_removes_anything() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("new", "n");
        let before = a.all();
        for said in bad_answers() {
            // To every request, and to every one but the first question.
            for spare in ["", "/state"] {
                let say = said.clone();
                wire.lie(move |_, path| (path != spare).then(|| say.clone()));
                for goal in [Goal::Look, Goal::Quiet, Goal::Full] {
                    let end = a.sync(&wire, goal);
                    assert!(!matches!(end, Ok(End::Replaced(..))), "{said:?}");
                    assert!(matches!(end, Err(_) | Ok(End::Looked)), "{said:?} {end:?}");
                }
                assert_eq!(a.all(), before, "{said:?}");
            }
        }
        wire.honest();
        synced(a.sync(&wire, Goal::Quiet));
        assert_eq!(wire.alive().len(), 2);
    }

    #[test]
    fn a_record_missing_from_the_list_removes_nothing_and_goes_up_again() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w");
        synced(a.sync(&wire, Goal::Quiet));
        wire.kept.lock().unwrap().records.clear();
        synced(a.sync(&wire, Goal::Quiet));
        assert_eq!((a.all(), wire.alive().len()), (pairs(&[("work", "w")]), 1));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_an_empty_account() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("changed", "1");
        a.sign_in("same", "s");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("changed", "2"); // not sent yet
        let (items, all, puts) = (a.files.items(), a.all(), wire.kept.lock().unwrap().puts);
        let entry = |id: &str, version: &str| format!(r#"{{"id":"{id}","version":{version},"size":9,"at":1,"gone":false}}"#);
        let good = format!(r#"{{"records":[{},{}]}}"#, entry(&items[0].id, "1"), entry(&items[1].id, "1"));
        let mut lists: Vec<(u16, String)> = (0..good.len()).map(|n| (200, good[..n].to_string())).collect();
        lists.extend(["<html><body>Sign in to the Wi-Fi</body></html>", "{}", "[]", "null", r#"{"records":null}"#, r#"{"records":{}}"#, r#"{"records":"[]"}"#, r#"{"error":"No."}"#].map(|t| (200, t.to_string())));
        // One bad entry next to a good one.
        let bad = [entry("", "1"), entry("../x", "1"), entry(&items[1].id.to_uppercase(), "1"), entry(&items[1].id, "0"), entry(&items[1].id, "-1"), entry(&items[1].id, "1.5"), entry(&items[1].id, "\"1\""), entry(&items[1].id, "null"), "{}".into(), "null".into(), "7".into()];
        lists.extend(bad.map(|b| (200, format!(r#"{{"records":[{},{b}]}}"#, entry(&items[0].id, "1")))));
        // A list that would do, or an empty one, with another status.
        lists.extend([201, 202, 204, 206, 302, 404, 500].into_iter().flat_map(|status| [(status, good.clone()), (status, r#"{"records":[]}"#.to_string())]));
        for (status, list) in lists {
            let said = list.clone();
            wire.lie(move |method, path| (method == "GET" && path == "/records").then(|| Ok((status, said.clone().into_bytes()))));
            for state in ["active", "handover"] {
                wire.set(&a.token, state);
                assert!(a.sync(&wire, Goal::Full).is_err(), "{status} {list}");
                assert_eq!((a.files.items(), a.all()), (items.clone(), all.clone()), "{status} {list}");
                let kept = wire.kept.lock().unwrap();
                assert_eq!((kept.puts, kept.sessions[0].1), (puts, state), "{status} {list}");
            }
        }
        wire.honest();
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Quiet));
        assert_eq!(a.all(), pairs(&[("changed", "2"), ("same", "s")]));
        let kept = wire.kept.lock().unwrap();
        assert_eq!((kept.records.len(), kept.records[&items[0].id].0), (2, 2), "the change went up as the next version of the same record");
    }

    #[test]
    fn an_older_version_from_the_server_is_refused() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "old");
        synced(a.sync(&wire, Goal::Quiet));
        let old = wire.kept.lock().unwrap().records.clone();
        a.sign_in("work", "new");
        synced(a.sync(&wire, Goal::Quiet));
        wire.kept.lock().unwrap().records = old.clone();
        assert!(matches!(a.sync(&wire, Goal::Full), Ok(End::Synced(t)) if t.len() == 1 && t[0].name == "work"));
        assert_eq!(a.login("work"), "new");
        // Or passed off as a newer one.
        let (id, (_, bytes, _)) = old.into_iter().next().unwrap();
        wire.kept.lock().unwrap().records.insert(id, (9, bytes, false));
        assert!(matches!(a.sync(&wire, Goal::Full), Ok(End::Synced(t)) if t.len() == 1));
        assert_eq!(a.login("work"), "new");
    }

    #[test]
    fn a_replaced_device_first_sends_what_the_server_never_had() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("only here", "x"); // no valid name: not a profile
        a.sign_in("only-here", "x");
        a.sign_in("mute", "m");
        a.mute.push("mute".into());
        wire.set(&a.token, "replaced");
        // Not while it cannot send.
        wire.lie(|method, _| (method == "PUT").then(|| Err("The connection to the server was lost.".into())));
        assert!(a.sync(&wire, Goal::Look).is_err());
        wire.honest();
        let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) else { panic!() };
        assert_eq!(left.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["mute"]);
        a.leave().unwrap();
        assert_eq!(a.files.names(), ["mute"], "what could not be sent stays");
        assert_eq!(wire.alive().len(), 2);
    }

    /// It was away while another device took over and changed the password: the server takes nothing from it any more.
    #[test]
    fn a_device_shut_out_by_a_new_password_keeps_all_it_had_not_sent() {
        let lost = |only: &'static str| move |method: &str, path: &str| (method == "PUT" && path.ends_with(only)).then(|| Err("The connection to the server was lost.".into()));
        let wire = Fake::default();
        let mut a = with_bookmarks(&wire);
        a.sign_in("same", "s");
        wire.lie(lost(COMMON));
        assert!(a.sync(&wire, Goal::Full).is_err());
        a.sign_in("work", "2");
        a.sign_in("draft", "d");
        a.sign_in("late", "l");
        wire.lie(lost(""));
        assert!(a.sync(&wire, Goal::Full).is_err());
        assert!(a.files.item(Some("draft".into())).sending.is_some(), "tried once already: a 403 now would pass for a lost answer");
        assert!(a.files.item(None).sending.is_some());
        wire.honest();
        let puts = wire.kept.lock().unwrap().puts;

        wire.set(&a.token, "shut");
        for _ in 0..2 {
            let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) else { panic!() };
            assert_eq!(left.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["draft", "late", "work", SHARED]);
            a.leave().unwrap();
            assert_eq!(a.all(), pairs(&[("draft", "d"), ("late", "l"), ("work", "2")]), "only what is safe there goes");
            assert_eq!(bookmarks(&a).as_deref(), Some(BOOKMARKS));
        }
        assert_eq!(wire.kept.lock().unwrap().puts, puts, "nothing got in");
        // Logged in here with the new password.
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(a.all(), pairs(&[("draft", "d"), ("late", "l"), ("same", "s"), ("work", "2")]));
        assert!(a.files.unsaved().is_empty());
    }

    #[test]
    fn a_change_not_backed_up_when_another_device_takes_over_stays() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("work", "2");
        wire.set(&a.token, "replaced");
        let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) else { panic!() };
        assert_eq!(names(&left), ["work"]);
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("work", "2")]));
        assert_eq!(wire.kept.lock().unwrap().records.values().next().unwrap().0, 1, "and nothing was written over");
    }

    #[test]
    fn a_refused_version_is_not_sent() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        a.sign_in("same", "s");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("work", "2");
        a.sign_in("new", "n");
        let refuse = |wire: &Fake| wire.lie(|method, _| (method == "PUT").then(|| Ok((409, br#"{"error":"Another version was saved first.","version":1}"#.to_vec()))));
        refuse(&wire);
        for goal in [Goal::Quiet, Goal::Full] {
            assert!(a.sync(&wire, goal).is_err());
            assert_eq!(a.files.unsaved(), ["new", "work"], "logging out names them");
        }
        // Replaced meanwhile. The refusal is no reason to think that the server has them.
        wire.set(&a.token, "replaced");
        let left = |end| match end {
            Ok(End::Replaced(_, left)) => left.into_iter().map(|t| t.name).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(left(a.sync(&wire, Goal::Look)), ["new", "work"]);
        assert_eq!(a.files.safe(), ["same"]);
        wire.honest();
        assert_eq!(left(a.sync(&wire, Goal::Look)), ["work"], "the server takes what it never had");
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("work", "2")]));
        // The user logs in here again, and the next sync settles it.
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(a.all(), pairs(&[("new", "n"), ("same", "s"), ("work", "2")]));
        assert!(a.files.unsaved().is_empty());
    }

    #[test]
    fn a_full_server_is_said_in_its_words_and_loses_nothing() {
        const WORDS: &str = "wisp's server is full, so it cannot save anything new. Nothing on this device is lost. Try again later.";
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("work", "2");
        a.sign_in("new", "n");
        wire.lie(|method, _| (method == "PUT").then(|| Ok((507, format!(r#"{{"error":"{WORDS}","code":"server-full"}}"#).into_bytes()))));
        for goal in [Goal::Quiet, Goal::Full] {
            assert_eq!(a.sync(&wire, goal).map(|_| ()), Err(Fault::Other(WORDS.to_string())));
            assert_eq!(a.files.unsaved(), ["new", "work"], "logging out names them");
            assert_eq!(a.all(), pairs(&[("new", "n"), ("work", "2")]));
        }
        wire.honest();
        synced(a.sync(&wire, Goal::Full));
        assert!(a.files.unsaved().is_empty());
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        assert_eq!(b.all(), pairs(&[("new", "n"), ("work", "2")]));
    }

    #[test]
    fn a_profile_refused_because_the_account_is_full_is_not_too_big() {
        const WORDS: &str = "An account holds 2000 profiles at most.";
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("new", "n");
        wire.lie(|method, _| (method == "PUT").then(|| Ok((413, format!(r#"{{"error":"{WORDS}","code":"full"}}"#).into_bytes()))));
        let left = |end: Result<End, Fault>| match end {
            Ok(End::Synced(left)) => left,
            other => panic!("{other:?}"),
        };
        for goal in [Goal::Quiet, Goal::Full] {
            assert_eq!(left(a.sync(&wire, goal)), [Trouble { name: "new".into(), why: WORDS.into() }]);
            assert!(!a.files.item(Some("new".into())).big, "it was noted as too big");
            assert_eq!(a.files.unsaved(), ["new"], "logging out names it");
        }
        // Another device takes over: it is kept here, for the reason the server gave.
        wire.set(&a.token, "replaced");
        match a.sync(&wire, Goal::Quiet) {
            Ok(End::Replaced(_, left)) => assert_eq!(left, [Trouble { name: "new".into(), why: WORDS.into() }]),
            other => panic!("{other:?}"),
        }
    }

    /// A device with one profile and bookmarks of another account, which this server never had.
    fn with_bookmarks(wire: &Fake) -> Device {
        let (old, new) = (account::random(), account::random());
        let a = Device::new("a", new).with(wire, "active");
        a.sign_in("work", "1");
        let sealed = account::seal_record(&old, COMMON, 4, BOOKMARKS);
        a.files.took(COMMON, &Held { version: 4, mark: record::mark(BOOKMARKS).unwrap(), waits: false, used: false, sealed }).unwrap();
        a.files.move_over(&old, &new).unwrap();
        a
    }
    const BOOKMARKS: &str = r#"{"wisp":"1","bookmarks":[["https://a.example","A"]],"home":"https://h.example"}"#;

    fn bookmarks(a: &Device) -> Option<String> {
        a.files.held(None).and_then(|h| account::open_record(&a.data, COMMON, h.version, &h.sealed))
    }

    #[test]
    fn bookmarks_that_could_not_be_saved_are_named_and_stay() {
        let refusals: [Say; 4] = [
            Ok((409, br#"{"error":"Another version was saved first.","version":1}"#.to_vec())),
            Ok((500, br#"{"error":"No."}"#.to_vec())),
            Ok((200, b"<html>Sign in to the Wi-Fi</html>".to_vec())),
            Err("The connection to the server was lost.".into()),
        ];
        for said in refusals {
            let wire = Fake::default();
            let mut a = with_bookmarks(&wire);
            let refuse = |wire: &Fake| {
                let say = said.clone();
                wire.lie(move |method, path| (method == "PUT" && path.ends_with(COMMON)).then(|| say.clone()));
            };
            refuse(&wire);
            // Logging out sends everything first, and names them.
            assert!(a.sync(&wire, Goal::Full).is_err(), "{said:?}");
            assert_eq!(a.files.unsaved(), [SHARED], "{said:?}");
            // Another device takes over: they stay.
            wire.set(&a.token, "replaced");
            if let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) {
                assert_eq!(left.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), [SHARED], "{said:?}");
            }
            a.leave().unwrap();
            assert!(a.files.names().is_empty(), "the profile was sent");
            assert_eq!(bookmarks(&a).as_deref(), Some(BOOKMARKS), "{said:?}");
            // Logged in here again.
            wire.honest();
            wire.set(&a.token, "active");
            synced(a.sync(&wire, Goal::Full));
            assert!(a.files.unsaved().is_empty());
            let there = wire.kept.lock().unwrap().records[COMMON].clone();
            assert_eq!(account::open_record(&a.data, COMMON, there.0, &there.1).as_deref(), Some(BOOKMARKS));
            a.leave().unwrap();
            assert!(a.files.items().is_empty(), "the server has all of it");
        }
    }

    /// Bookmarks backed up twice, and what the server kept of the first time.
    fn saved_twice(wire: &Fake) -> (Device, (u64, Vec<u8>, bool)) {
        let mut a = Device::new("a", account::random()).with(wire, "active");
        mark(&a, &["old"]);
        synced(a.sync(wire, Goal::Full));
        let old = wire.kept.lock().unwrap().records[COMMON].clone();
        mark(&a, &["new"]);
        synced(a.sync(wire, Goal::Full));
        (a, old)
    }

    fn named(end: Result<End, Fault>) {
        let Ok(End::Synced(left)) = end else { panic!("{end:?}") };
        assert_eq!(names(&left), [SHARED]);
    }

    /// A server that was tampered with cannot bring an older copy back, neither as it is nor after it
    /// first left the record out or called it deleted.
    #[test]
    fn an_older_copy_of_the_bookmarks_is_refused_however_the_server_goes_about_it() {
        type Tamper = fn(&mut Kept, (u64, Vec<u8>, bool));
        let ways: [Tamper; 3] = [
            |kept, old| drop(kept.records.insert(COMMON.into(), old)),
            |kept, _| drop(kept.records.remove(COMMON)),
            |kept, _| drop(kept.records.insert(COMMON.into(), (9, Vec::new(), true))),
        ];
        for (way, tamper) in ways.into_iter().enumerate() {
            let wire = Fake::default();
            let (mut a, old) = saved_twice(&wire);
            tamper(&mut wire.kept.lock().unwrap(), old.clone());
            let puts = wire.kept.lock().unwrap().puts;
            named(a.sync(&wire, Goal::Full));
            assert_eq!(marks(&a), ["new"], "way {way}");
            assert_eq!(wire.kept.lock().unwrap().puts, puts, "way {way}: sent as new, it would forget what was seen");
            assert_eq!(a.files.unsaved(), [SHARED], "way {way}: logging out asks first");
            // Then the older copy, which by now would count as newer had anything been forgotten.
            wire.kept.lock().unwrap().records.insert(COMMON.into(), old);
            named(a.sync(&wire, Goal::Full));
            assert_eq!(marks(&a), ["new"], "way {way}");
            // Also when another device is then said to have taken over: what is only here stays.
            wire.set(&a.token, "replaced");
            let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) else { panic!() };
            assert_eq!(names(&left), [SHARED], "way {way}");
            a.leave().unwrap();
            assert_eq!(marks(&a), ["new"], "way {way}");
        }
    }

    /// The list is as it should be, and only the download is an older copy.
    #[test]
    fn an_older_copy_of_the_bookmarks_that_comes_as_the_newest_is_refused() {
        let wire = Fake::default();
        let (mut a, (_, bytes, _)) = saved_twice(&wire);
        let had = a.files.item(None).version;
        wire.kept.lock().unwrap().records.insert(COMMON.into(), (had + 1, bytes, false));
        named(a.sync(&wire, Goal::Full));
        assert_eq!((marks(&a), a.files.item(None).version), (vec!["new".to_string()], had));
    }

    #[test]
    fn a_server_that_is_right_again_is_believed_again() {
        let wire = Fake::default();
        let (mut a, old) = saved_twice(&wire);
        let good = wire.kept.lock().unwrap().records.insert(COMMON.into(), old).unwrap();
        named(a.sync(&wire, Goal::Full));
        wire.kept.lock().unwrap().records.insert(COMMON.into(), good);
        synced(a.sync(&wire, Goal::Quiet));
        assert!(a.files.unsaved().is_empty());
    }

    /// Every device has the bookmarks under the one id, so "not from you any more" says nothing about ours.
    #[test]
    fn a_replaced_device_does_not_take_another_devices_bookmarks_for_its_own_arrived() {
        let wire = Fake::default();
        let mut a = with_bookmarks(&wire);
        wire.lie(|method, path| (method == "PUT" && path.ends_with(COMMON)).then(|| Err("The connection to the server was lost.".into())));
        assert!(a.sync(&wire, Goal::Full).is_err());
        let theirs = r#"{"wisp":"1","bookmarks":[["https://b.example","B"]]}"#;
        wire.kept.lock().unwrap().records.insert(COMMON.into(), (1, account::seal_record(&a.data, COMMON, 1, theirs), false));
        wire.honest();
        wire.set(&a.token, "replaced");
        let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) else { panic!() };
        assert_eq!(left.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), [SHARED]);
        a.leave().unwrap();
        assert_eq!(bookmarks(&a).as_deref(), Some(BOOKMARKS));
        assert_eq!(a.files.unsaved(), [SHARED]);
    }

    #[test]
    fn unsaved_bookmarks_that_do_not_open_are_named_and_not_dropped() {
        let wire = Fake::default();
        let mut a = with_bookmarks(&wire);
        let (lost, new) = (account::random(), account::random());
        a.files.move_over(&lost, &new).unwrap();
        assert_eq!(bookmarks(&a).as_deref(), Some(BOOKMARKS), "with the key they came with");
        a.data = new;
        let Ok(End::Synced(left)) = a.sync(&wire, Goal::Full) else { panic!() };
        assert_eq!(left.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), [SHARED]);
        assert_eq!(a.files.unsaved(), [SHARED]);
    }

    #[test]
    fn a_page_of_the_wifi_is_not_the_servers_word_that_it_has_a_profile() {
        for page in ["<html><body>Sign in to the Wi-Fi</body></html>", r#"{"version":2"#, "{}", r#"{"version":7}"#, ""] {
            let (wire, data) = (Fake::default(), account::random());
            let mut a = Device::new("a", data).with(&wire, "active");
            for name in ["deleted", "same", "work"] {
                a.sign_in(name, "1");
            }
            synced(a.sync(&wire, Goal::Quiet));
            a.sign_in("work", "2");
            a.sign_in("new", "n");
            let answer = |wire: &Fake, methods: &'static [&str]| wire.lie(move |method, path| (methods.contains(&method) && path != "/state").then(|| Ok((200, page.as_bytes().to_vec()))));
            // Logging out sends everything first, and names what was not taken.
            answer(&wire, &["PUT"]);
            assert!(a.sync(&wire, Goal::Full).is_err(), "{page}");
            assert_eq!(a.files.unsaved(), ["new", "work"], "{page}");
            // Replaced: both stay, whatever is said to the one the server may still take.
            wire.set(&a.token, "replaced");
            let _ = a.sync(&wire, Goal::Look);
            assert_eq!((a.files.safe(), a.files.unsaved()), (vec!["deleted".to_string(), "same".to_string()], vec!["new".to_string(), "work".to_string()]), "{page}");
            wire.honest();
            assert!(matches!(a.sync(&wire, Goal::Look), Ok(End::Replaced(_, t)) if t.len() == 1 && t[0].name == "work"), "{page}");
            a.leave().unwrap();
            assert_eq!(a.all(), pairs(&[("work", "2")]), "{page}");
            // Logged in here again.
            wire.set(&a.token, "active");
            synced(a.sync(&wire, Goal::Full));
            assert_eq!(a.all(), pairs(&[("deleted", "1"), ("new", "n"), ("same", "1"), ("work", "2")]), "{page}");
            // One deleted here is not forgotten before the server knows.
            if !page.starts_with('{') || page.ends_with("2") {
                a.files.deleting("deleted").unwrap();
                a.remove("deleted".into()).unwrap();
                answer(&wire, &["DELETE"]);
                assert!(a.sync(&wire, Goal::Quiet).is_err(), "{page}");
                assert_eq!(a.files.removed().len(), 1, "{page}");
                wire.honest();
                synced(a.sync(&wire, Goal::Quiet));
                assert_eq!((a.files.removed().len(), wire.alive().len()), (0, 3), "{page}");
            }
        }
    }

    #[test]
    fn a_replaced_device_keeps_what_the_server_has_another_version_of() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        // It arrives, and its answer does not.
        let fuse = Arc::new(AtomicI64::new(5));
        *wire.fuse.lock().unwrap() = Some(fuse.clone());
        assert!(a.sync(&wire, Goal::Quiet).is_err());
        fuse.store(i64::MAX, SeqCst);
        assert_eq!(wire.alive().len(), 1);
        a.sign_in("work", "2");
        wire.set(&a.token, "replaced");
        assert!(matches!(a.sync(&wire, Goal::Look), Ok(End::Replaced(_, t)) if t.len() == 1 && t[0].name == "work"));
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("work", "2")]));
    }

    #[test]
    fn a_page_left_open_is_looked_at_before_a_replaced_device_gives_it_up() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        for name in ["idle", "used"] {
            a.sign_in(name, "1");
        }
        synced(a.sync(&wire, Goal::Quiet));
        for name in ["idle", "used"] {
            a.files.note(Some(name), "a").unwrap();
        }
        fs::write(a.files.root.join("used").join(WEB), "2").unwrap();
        wire.set(&a.token, "replaced");
        assert!(matches!(a.sync(&wire, Goal::Look), Ok(End::Replaced(_, t)) if t.len() == 1 && t[0].name == "used"));
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("used", "2")]));
    }

    #[test]
    fn an_account_made_again_under_the_same_name_takes_no_profile_for_its_own() {
        let (wire, old) = (Fake::default(), account::random());
        let mut a = Device::new("a", old).with(&wire, "active");
        a.sign_in("work", "a's");
        a.sign_in("shop", "s");
        synced(a.sync(&wire, Goal::Quiet));
        let mut b = Device::new("b", old).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        b.sign_in("work", "b's");
        // The account is deleted and made again: another key, and versions start over.
        let (again, new) = (Fake::default(), account::random());
        let before: Vec<String> = a.files.items().into_iter().map(|i| i.id).collect();
        for d in [&mut a, &mut b] {
            again.login(&d.token, "active");
            d.files.move_over(&old, &new).unwrap();
            d.data = new;
            assert!(d.files.items().iter().all(|i| i.version == 0 && !before.contains(&i.id) && i.sending.is_none()), "{:?}", d.files.items());
        }
        synced(b.sync(&again, Goal::Full));
        synced(b.sync(&again, Goal::Full));
        synced(a.sync(&again, Goal::Full));
        let mut logins: Vec<String> = a.all().into_iter().map(|(_, v)| v).collect();
        logins.sort();
        assert_eq!(logins, ["a's", "b's", "s", "s"], "neither is taken for an older version of the other");
    }

    #[test]
    fn a_profile_the_server_does_not_list_gets_a_new_id() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w");
        synced(a.sync(&wire, Goal::Quiet));
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full)); // it waits here for its first opening
        let old = wire.alive();
        wire.kept.lock().unwrap().records.clear();
        // Cut short at every step, too.
        for cut in 0.. {
            b.files.fuse.store(cut, SeqCst);
            let whole = b.sync(&wire, Goal::Quiet).is_ok();
            b.files.fuse.store(i64::MAX, SeqCst);
            assert_eq!(b.all(), pairs(&[("work", "w")]), "cut {cut}");
            if whole {
                break;
            }
        }
        synced(b.sync(&wire, Goal::Quiet));
        let now = wire.alive();
        assert!(now.len() == 1 && now != old);
        assert!(b.files.items()[0].waits);
        let mut c = Device::new("c", data).with(&wire, "active");
        synced(c.sync(&wire, Goal::Full));
        assert_eq!(c.all(), pairs(&[("work", "w")]));
    }

    #[test]
    fn what_waits_and_cannot_be_opened_is_named_and_never_dropped() {
        let (first, old) = (Fake::default(), account::random());
        let mut a = Device::new("a", old).with(&first, "active");
        a.sign_in("work", "w");
        synced(a.sync(&first, Goal::Quiet));
        let mut b = Device::new("b", old).with(&first, "active");
        synced(b.sync(&first, Goal::Full));
        // The key it is locked with is not here any more.
        let (second, new) = (Fake::default(), account::random());
        second.login(&b.token, "active");
        b.files.move_over(&account::random(), &new).unwrap();
        b.data = new;
        let named = |end| matches!(end, Ok(End::Synced(t) | End::Replaced(_, t)) if t.len() == 1 && t[0].name == "work");
        assert!(named(b.sync(&second, Goal::Full)));
        assert!(named(b.sync(&second, Goal::Quiet)), "each time");
        assert_eq!(b.files.unsaved(), ["work"]);
        second.set(&b.token, "replaced");
        assert!(named(b.sync(&second, Goal::Look)));
        b.leave().unwrap();
        assert_eq!(b.files.names(), ["work"]);
        // The user logs in to the account it came from: it is whole.
        b.files.move_over(&new, &old).unwrap();
        b.data = old;
        assert_eq!(b.all(), pairs(&[("work", "w")]));
        synced(b.sync(&first, Goal::Full));
        assert_eq!(first.alive().len(), 1);
    }

    /// `n` letters that packing takes little off (to about three quarters), the same each time for a seed.
    fn noise(n: usize, seed: u64) -> String {
        let mut x = seed | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                char::from(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+-"[(x >> 32) as usize & 63])
            })
            .collect()
    }

    /// Too big as it goes (over 6 MB packed), and too big unpacked though packed it is tiny.
    #[test]
    fn a_profile_that_unpacks_past_the_limit_is_named_and_stays() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", &"x".repeat(account::UNPACKED_MAX));
        let Ok(End::Synced(left)) = a.sync(&wire, Goal::Quiet) else { panic!() };
        assert_eq!(left.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["work"]);
        assert!(left[0].why.contains("32 MB") && !left[0].why.contains("6 MB"), "{}", left[0].why);
        assert_eq!(a.files.unsaved(), ["work"]);
    }

    #[test]
    fn a_profile_over_the_limit_is_named_and_stays() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("work", &noise(9 * 1024 * 1024, 1));
        a.sign_in("small", "s");
        let Ok(End::Synced(left)) = a.sync(&wire, Goal::Quiet) else { panic!() };
        assert_eq!(left.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["work"]);
        assert!(left[0].why.contains("6 MB"), "{}", left[0].why);
        assert_eq!(a.files.unsaved(), ["work"]);
        wire.set(&a.token, "replaced");
        assert!(matches!(a.sync(&wire, Goal::Look), Ok(End::Replaced(..))));
        a.leave().unwrap();
        assert_eq!(a.files.names(), ["work"]);
    }

    #[test]
    fn a_new_data_key_takes_everything_along_also_when_it_is_cut_short() {
        let (first, old) = (Fake::default(), account::random());
        let mut a = Device::new("a", old).with(&first, "active");
        for name in ["one", "two", "three"] {
            a.sign_in(name, name);
        }
        synced(a.sync(&first, Goal::Quiet));
        for cut in 0.. {
            let mut b = Device::new("b", old).with(&first, "active");
            synced(b.sync(&first, Goal::Full)); // all three only wait in their records
            b.open("two");
            let new = account::random();
            b.files.fuse.store(cut, SeqCst);
            let whole = b.files.move_over(&old, &new).is_ok();
            b.files.fuse.store(i64::MAX, SeqCst);
            b.files.move_over(&old, &new).unwrap();
            let second = Fake::default();
            second.login(&b.token, "active");
            b.data = new;
            synced(b.sync(&second, Goal::Quiet));
            assert_eq!(b.all(), pairs(&[("one", "one"), ("three", "three"), ("two", "two")]), "cut {cut}");
            assert_eq!(second.alive().len(), 3);
            if whole {
                assert!(cut > 3);
                break;
            }
        }
    }

    /// Run `act` with wisp killed at every step there is, one after another, disk and network alike.
    /// `check` starts wisp again, lets it finish, and looks at the result.
    fn killed_everywhere(name: &str, build: impl Fn(&Fake) -> Vec<Device>, act: impl Fn(&Fake, &mut [Device]) -> Result<(), Fault>, check: impl Fn(&Fake, &mut [Device], i64)) {
        for cut in 0.. {
            let wire = Fake::default();
            let mut devices = build(&wire);
            let fuse = Arc::new(AtomicI64::new(cut));
            for d in &mut devices {
                d.files.fuse = fuse.clone();
            }
            *wire.fuse.lock().unwrap() = Some(fuse.clone());
            let whole = act(&wire, &mut devices).is_ok() && fuse.load(SeqCst) > 0;
            fuse.store(i64::MAX, SeqCst);
            for d in &devices {
                d.files.empty_trash();
                d.files.wake();
            }
            check(&wire, &mut devices, cut);
            if whole {
                assert!(cut > 8, "{name}: only {cut} steps");
                println!("{name}: killed at {cut} places");
                return;
            }
        }
    }

    #[test]
    fn killed_during_the_first_upload_nothing_is_lost_or_doubled() {
        let build = |wire: &Fake| {
            let a = Device::new("a", [9; 32]).with(wire, "active");
            for name in ["one", "two", "three"] {
                a.sign_in(name, name);
            }
            network::save(&a.files.root.join("two"), &proxy()).unwrap();
            vec![a]
        };
        killed_everywhere("first upload", build, |wire, d| d[0].sync(wire, Goal::Full).map(drop), |wire, d, cut| {
            assert_eq!(d[0].all(), pairs(&[("one", "one"), ("three", "three"), ("two", "two")]), "cut {cut}");
            synced(d[0].sync(wire, Goal::Full));
            assert_eq!(wire.alive().len(), 3, "cut {cut}");
            let mut b = Device::new("b", [9; 32]).with(wire, "active");
            synced(b.sync(wire, Goal::Full));
            assert_eq!(b.all(), d[0].all(), "cut {cut}");
        });
    }

    #[test]
    fn killed_during_a_sync_both_ways_nothing_is_lost_or_doubled() {
        let build = |wire: &Fake| {
            let mut a = Device::new("a", [9; 32]).with(wire, "active");
            for name in ["changed", "renamed", "deleted", "same"] {
                a.sign_in(name, name);
            }
            synced(a.sync(wire, Goal::Full));
            let mut b = Device::new("b", [9; 32]).with(wire, "active");
            synced(b.sync(wire, Goal::Full));
            a.sign_in("changed", "changed 2");
            a.files.rename("renamed", "other").unwrap();
            a.files.note(Some("other"), "s").unwrap();
            a.files.deleting("deleted").unwrap();
            a.remove("deleted".into()).unwrap();
            a.sign_in("proxied", "p");
            network::save(&a.files.root.join("proxied"), &proxy()).unwrap();
            synced(a.sync(wire, Goal::Full));
            // Taken in by b: one it changed too is the server's; one only b has, with a name that is taken.
            b.sign_in("proxied", "of b");
            vec![b, a]
        };
        killed_everywhere("a sync", build, |wire, d| d[0].sync(wire, Goal::Full).map(drop), |wire, d, cut| {
            for name in d[0].files.names() {
                let dir = d[0].files.root.join(&name);
                assert!(d[0].login(&name) != "p" || dir.join(network::LOCK).exists(), "cut {cut}: {name} could go around its proxy");
            }
            synced(d[0].sync(wire, Goal::Full));
            let want = pairs(&[("changed", "changed 2"), ("other", "renamed"), ("proxied", "p"), ("proxied-2", "of b"), ("same", "same")]);
            assert_eq!(d[0].all(), want, "cut {cut}");
            synced(d[1].sync(wire, Goal::Full));
            assert_eq!(d[1].all(), want, "cut {cut}");
        });
    }

    #[test]
    fn killed_while_a_replaced_device_gives_up_its_profiles_nothing_is_lost() {
        let build = |wire: &Fake| {
            let mut a = Device::new("a", [9; 32]).with(wire, "active");
            a.sign_in("old", "1");
            a.sign_in("same", "s");
            synced(a.sync(wire, Goal::Full));
            a.sign_in("new", "n"); // never backed up: the account takes it all the same
            wire.set(&a.token, "replaced");
            vec![a]
        };
        let act = |wire: &Fake, d: &mut [Device]| {
            match d[0].sync(wire, Goal::Look)? {
                End::Replaced(_, left) => assert!(left.is_empty()),
                other => panic!("{other:?}"),
            }
            d[0].leave()
        };
        killed_everywhere("being replaced", build, act, |wire, d, cut| {
            // It starts again, and is told the same.
            assert!(matches!(d[0].sync(wire, Goal::Look), Ok(End::Replaced(_, t)) if t.is_empty()), "cut {cut}");
            d[0].leave().unwrap();
            assert!(d[0].files.names().is_empty());
            let mut b = Device::new("b", [9; 32]).with(wire, "active");
            synced(b.sync(wire, Goal::Full));
            assert_eq!(b.all(), pairs(&[("new", "n"), ("old", "1"), ("same", "s")]), "cut {cut}");
        });
    }

    /// Three devices take turns with one account, in an order nobody thought of: sign in, rename, delete, back up, be
    /// killed at any step, take over with or without the one before hearing of it. Whatever was signed in last on
    /// some device, and not deleted there, is there in the end.
    #[test]
    fn whatever_the_order_the_last_sign_ins_are_kept() {
        let first: u64 = std::env::var("WISP_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
        let many: u64 = std::env::var("WISP_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        for seed in first..first + many {
            let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut dice = |sides: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 20) % sides
            };
            let wire = Fake::default();
            let mut all: Vec<Device> = ["a", "b", "c"].iter().map(|n| Device::new(&format!("{n}0"), [9; 32])).collect();
            wire.login(&all[0].token, "active");
            let (mut now, mut turn, mut value) = (0, 0, 0);
            let mut kept = std::collections::BTreeSet::new();
            let mut log: Vec<String> = Vec::new();
            for _ in 0..30 {
                let names = all[now].files.names();
                let some = (!names.is_empty()).then(|| names[dice(names.len().max(1) as u64) as usize].clone());
                match (dice(12), some) {
                    (0..=2, _) | (_, None) => {
                        let name = format!("p{}", dice(6));
                        if names.contains(&name) {
                            all[now].open(&name);
                            kept.remove(&all[now].login(&name));
                        }
                        value += 1;
                        log.push(format!("{now} signs {name} in: v{value}"));
                        all[now].sign_in(&name, &format!("v{value}"));
                        kept.insert(format!("v{value}"));
                    }
                    (3, Some(name)) => {
                        let new = format!("p{}", dice(9));
                        if !names.contains(&new) {
                            log.push(format!("{now} renames {name} to {new}"));
                            all[now].files.rename(&name, &new).unwrap();
                            all[now].files.note(Some(&new), "s").unwrap();
                        }
                    }
                    (4, Some(name)) => {
                        kept.remove(&all[now].login(&name));
                        log.push(format!("{now} deletes {name}"));
                        all[now].files.deleting(&name).unwrap();
                        all[now].remove(name).unwrap();
                    }
                    (5..=7, _) => {
                        // Killed after so many steps, or not at all.
                        let cut = if dice(2) == 0 { dice(40) as i64 } else { i64::MAX };
                        let fuse = Arc::new(AtomicI64::new(cut));
                        all[now].files.fuse = fuse.clone();
                        *wire.fuse.lock().unwrap() = Some(fuse.clone());
                        let goal = if dice(2) == 0 { Goal::Quiet } else { Goal::Full };
                        let end = all[now].sync(&wire, goal).is_ok();
                        fuse.store(i64::MAX, SeqCst);
                        all[now].files.empty_trash();
                        all[now].files.wake();
                        log.push(format!("{now} syncs, cut {cut}, whole {end}"));
                    }
                    _ => {
                        let next = (now + 1 + dice(2) as usize) % 3;
                        wire.set(&all[now].token, "replaced");
                        turn += 1;
                        all[next].token = format!("{:_<43}", format!("t{turn}"));
                        wire.login(&all[next].token, "active");
                        // It gets what the account has, before or after the other one gives up what it has.
                        let before = dice(2) == 0;
                        if before {
                            synced(all[next].sync(&wire, Goal::Full));
                        }
                        let hears = dice(3) > 0;
                        if hears && matches!(all[now].sync(&wire, Goal::Look), Ok(End::Replaced(..))) {
                            all[now].leave().unwrap();
                        }
                        synced(all[next].sync(&wire, Goal::Full));
                        log.push(format!("{next} takes over from {now}, first {before}, told {hears}"));
                        now = next;
                    }
                }
            }
            // Each logs in once more and backs up, so that all there is comes to one.
            for d in (0..3).chain([0]) {
                wire.set(&all[now].token, "replaced");
                turn += 1;
                all[d].token = format!("{:_<43}", format!("t{turn}"));
                wire.login(&all[d].token, "active");
                synced(all[d].sync(&wire, Goal::Full));
                now = d;
            }
            let there: Vec<String> = all[now].all().into_iter().map(|(_, v)| v).collect();
            let lost: Vec<&String> = kept.iter().filter(|v| !there.contains(v)).collect();
            assert!(lost.is_empty(), "seed {seed}: {lost:?} is nowhere, there is {:?}\n{}", all[now].all(), log.join("\n"));
        }
    }

    #[test]
    fn a_lost_answer_does_not_undo_what_the_user_did_since() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("work", "2");
        // The new version arrives, its answer does not.
        let fuse = Arc::new(AtomicI64::new(5));
        *wire.fuse.lock().unwrap() = Some(fuse.clone());
        assert!(a.sync(&wire, Goal::Quiet).is_err());
        fuse.store(i64::MAX, SeqCst);
        assert_eq!(wire.kept.lock().unwrap().records.values().next().unwrap().0, 2);
        a.sign_in("work", "3");
        synced(a.sync(&wire, Goal::Quiet));
        assert_eq!(a.login("work"), "3");
        assert_eq!(wire.kept.lock().unwrap().records.values().next().unwrap().0, 3);
    }

    #[test]
    fn what_the_device_is_to_the_account_is_remembered() {
        let a = Device::new("a", [1; 32]);
        assert_eq!(a.files.about(), About::default());
        for place in [Place::Out, Place::Here, Place::Moved, Place::Leaving] {
            let about = About { user: "u.1".into(), device: "Yash's \"Mac\"".into(), place, other: Some(Other { device: "PC\\é".into(), at: 1_700_000_000_123 }), synced: 1_700_000_000_456, first: place == Place::Here };
            a.files.set_about(&about).unwrap();
            assert_eq!(a.files.about(), about);
        }
    }

    // ---- what goes on while a sync runs ----

    fn names(troubles: &[Trouble]) -> Vec<&str> {
        troubles.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn a_profile_that_could_not_be_read_when_replaced_is_not_given_up() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("open", "1");
        a.sign_in("other", "o");
        synced(a.sync(&wire, Goal::Quiet));
        // It stayed open, and the user signed in there since. Then it gives no answer.
        a.files.note(Some("open"), "a").unwrap();
        fs::write(a.files.root.join("open").join(WEB), "2").unwrap();
        a.mute.push("open".into());
        wire.set(&a.token, "replaced");
        let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) else { panic!() };
        assert_eq!(names(&left), ["open"]);
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("open", "2")]));
    }

    /// Two devices that have "aaa" and "bbb" of one account; the profiles of the second only wait.
    fn waiting_pair(wire: &Fake) -> Device {
        let mut a = Device::new("a", [9; 32]).with(wire, "active");
        a.sign_in("aaa", "a");
        a.sign_in("bbb", "b");
        synced(a.sync(wire, Goal::Full));
        let mut b = Device::new("b", [9; 32]).with(wire, "active");
        synced(b.sync(wire, Goal::Full));
        for name in ["aaa", "bbb"] {
            fs::write(b.files.root.join(name).join("pinned"), "").unwrap();
            b.files.note(Some(name), "s").unwrap();
        }
        b
    }

    #[test]
    fn a_profile_opened_while_a_sync_runs_is_not_put_in_place_a_second_time() {
        let wire = Fake::default();
        let mut b = waiting_pair(&wire);
        b.meanwhile = Some(("aaa".into(), Box::new(|b: &Device| b.open("bbb"))));
        synced(b.sync(&wire, Goal::Quiet));
        assert!(!b.files.item(Some("bbb".into())).waits, "its old logins would be put over the new ones");
    }

    #[test]
    fn a_sign_in_made_while_a_sync_runs_is_not_counted_as_sent() {
        let wire = Fake::default();
        let mut b = waiting_pair(&wire);
        // Opened, signed in and closed again before the sync gets to it.
        b.meanwhile = Some(("aaa".into(), Box::new(|b: &Device| b.sign_in("bbb", "signed in"))));
        synced(b.sync(&wire, Goal::Quiet));
        wire.set(&b.token, "replaced");
        assert!(matches!(b.sync(&wire, Goal::Look), Ok(End::Replaced(..))));
        b.leave().unwrap();
        let mut c = Device::new("c", [9; 32]).with(&wire, "active");
        synced(c.sync(&wire, Goal::Full));
        let kept_here = b.files.names().contains(&"bbb".to_string()) && b.login("bbb") == "signed in";
        assert!(c.login("bbb") == "signed in" || kept_here, "the sign-in is nowhere");
    }

    #[test]
    fn a_sign_in_made_while_a_replaced_device_sends_its_last_words_stays() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("zzz", "1");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("aaa", "never sent");
        wire.set(&a.token, "replaced");
        // It has not heard: while the first is sent, the user signs in in the other.
        a.meanwhile = Some(("aaa".into(), Box::new(|a: &Device| a.sign_in("zzz", "signed in"))));
        assert!(matches!(a.sync(&wire, Goal::Look), Ok(End::Replaced(..))));
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("zzz", "signed in")]));
    }

    #[test]
    fn a_sign_in_made_while_the_last_upload_is_on_its_way_stays() {
        let (wire, data) = (Arc::new(Fake::default()), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        wire.set(&a.token, "replaced");
        // The upload takes a while, and the user, who has not heard, signs in meanwhile.
        let (files, touched) = (a.files.clone(), a.touched.clone());
        wire.lie(move |method, _| {
            if method == "PUT" {
                fs::write(files.root.join("work").join(WEB), "signed in").unwrap();
                files.note(Some("work"), "l").unwrap();
                touched.lock().unwrap().insert("work".into());
            }
            None
        });
        assert!(matches!(a.sync(&*wire, Goal::Look), Ok(End::Replaced(..))));
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("work", "signed in")]));
    }

    #[test]
    fn a_new_profile_under_an_old_name_is_not_sent_as_the_old_one() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("aaa", "a");
        a.sign_in("bbb", "b");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("aaa", "a 2");
        a.sign_in("bbb", "b 2");
        // While the first is read, the second is renamed and another one takes its name.
        a.meanwhile = Some(("aaa".into(), Box::new(|a: &Device| {
            a.files.rename("bbb", "old").unwrap();
            a.files.note(Some("old"), "s").unwrap();
            a.sign_in("bbb", "new one");
        })));
        let _ = a.sync(&wire, Goal::Quiet);
        synced(a.sync(&wire, Goal::Full));
        let mut c = Device::new("c", data).with(&wire, "active");
        synced(c.sync(&wire, Goal::Full));
        assert_eq!(c.all(), pairs(&[("aaa", "a 2"), ("bbb", "new one"), ("old", "b 2")]));
    }

    #[test]
    fn a_new_profile_with_an_open_page_goes_from_a_replaced_device_once_the_account_has_it() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("new", "1");
        a.live.insert("new".into());
        wire.set(&a.token, "replaced");
        assert!(matches!(a.sync(&wire, Goal::Look), Ok(End::Replaced(_, left)) if left.is_empty()));
        a.leave().unwrap();
        assert!(a.files.names().is_empty(), "it would be in use on two devices: {:?}", a.files.names());
    }

    #[test]
    fn one_deleted_while_a_replaced_device_finishes_is_not_named_as_left_behind() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("aaa", "1");
        a.sign_in("zzz", "1");
        synced(a.sync(&wire, Goal::Full));
        a.sign_in("aaa", "2");
        a.sign_in("zzz", "2");
        wire.set(&a.token, "replaced");
        a.meanwhile = Some(("aaa".into(), Box::new(|a: &Device| a.files.discard(Some("zzz")).unwrap())));
        let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) else { panic!() };
        assert_eq!(names(&left), ["aaa"]);
    }

    #[test]
    fn a_sign_in_made_while_the_newer_copy_is_on_its_way_down_is_not_written_over() {
        /// The user signs in while the profile is being fetched.
        struct SignsIn<'a> {
            wire: &'a Fake,
            files: Files,
            touched: Arc<Mutex<std::collections::BTreeSet<String>>>,
        }
        impl Wire for SignsIn<'_> {
            fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], most: usize) -> Say {
                if method == "GET" && path.starts_with("/records/") {
                    fs::write(self.files.root.join("work").join(WEB), "mine").unwrap();
                    self.files.note(Some("work"), "l").unwrap();
                    self.touched.lock().unwrap().insert("work".to_string());
                }
                self.wire.send(method, path, headers, body, most)
            }
        }
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Full));
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        b.sign_in("work", "theirs");
        synced(b.sync(&wire, Goal::Full));
        wire.set(&a.token, "active");
        let during = SignsIn { wire: &wire, files: a.files.clone(), touched: a.touched.clone() };
        synced(a.sync(&during, Goal::Full));
        assert_eq!(a.all(), pairs(&[("work", "theirs"), ("work-2", "mine")]));
    }

    #[test]
    fn more_cookies_than_a_profile_may_have_are_not_cut_off_and_called_saved() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", &format!("many {}", share::COOKIES_MAX + 1));
        let Ok(End::Synced(left)) = a.sync(&wire, Goal::Quiet) else { panic!() };
        assert_eq!(names(&left), ["work"]);
        wire.set(&a.token, "replaced");
        assert!(matches!(a.sync(&wire, Goal::Look), Ok(End::Replaced(..))));
        a.leave().unwrap();
        assert_eq!(a.files.names(), ["work"]);
    }

    #[test]
    fn a_proxy_password_that_cannot_be_read_is_not_left_behind() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w");
        network::save(&a.files.root.join("work"), &proxy()).unwrap();
        a.no_passwords = true;
        // The account knows nothing of this proxy, so the profile is not there without it.
        let Ok(End::Synced(left)) = a.sync(&wire, Goal::Quiet) else { panic!() };
        assert_eq!(names(&left), ["work"]);
        assert_eq!(a.files.unsaved(), ["work"]);
        a.no_passwords = false;
        synced(a.sync(&wire, Goal::Quiet));
        // Now it does: a password that cannot be read does not stop the other changes.
        a.no_passwords = true;
        a.sign_in("work", "w2");
        synced(a.sync(&wire, Goal::Quiet));
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        assert!(network::load_checked(&b.files.root.join("work")).unwrap() == proxy());
    }

    #[test]
    fn a_proxy_not_sent_yet_is_not_taken_off_by_the_servers_newer_copy() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w");
        synced(a.sync(&wire, Goal::Quiet));
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        b.open("work");
        // b gives it a proxy and cannot send that; meanwhile a's newer copy, without one, is there.
        network::save(&b.files.root.join("work"), &proxy()).unwrap();
        b.files.note(Some("work"), "s").unwrap();
        a.sign_in("work", "w2");
        synced(a.sync(&wire, Goal::Quiet));
        synced(b.sync(&wire, Goal::Full));
        let dir = b.files.root.join("work");
        assert!(network::load_checked(&dir).is_ok_and(|p| p == proxy()), "it would go direct");
        assert_eq!(b.login("work"), "w2");
        // And the account learns of the proxy.
        synced(b.sync(&wire, Goal::Full));
        synced(a.sync(&wire, Goal::Full));
        assert!(network::load_checked(&a.files.root.join("work")).unwrap() == proxy());
    }

    #[test]
    fn what_is_noted_about_a_profile_is_never_half_written() {
        let a = Device::new("a", [1; 32]);
        a.sign_in("work", "w"); // notes "l"
        let (file, before) = (a.files.root.join("work").join(CHANGED), a.files.root.join("before"));
        // The same file under another name: writing into it in place would change both.
        fs::hard_link(&file, &before).unwrap();
        a.files.note(Some("work"), "s").unwrap();
        assert_eq!(fs::read_to_string(before).unwrap(), "l", "written in place: killed half way, nothing is noted");
        assert!(a.files.item(Some("work".into())).logins && a.files.item(Some("work".into())).settings);
    }

    /// A device that was replaced keeps what it never backed up. Logged in here again, that must not be
    /// overwritten by what the account has meanwhile, and must not overwrite it: both stay.
    /// The server takes what is sent, and the answer never arrives.
    struct Unheard<'a>(&'a Fake);

    impl Wire for Unheard<'_> {
        fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], most: usize) -> Say {
            let said = self.0.send(method, path, headers, body, most);
            if method == "PUT" { Err("The server did not answer in time.".into()) } else { said }
        }
    }

    /// "work" was sent as "w1" and nobody heard the answer. `since`: signed in again after that. Then
    /// another device had the account and did `there`, and this one is logged in again.
    fn unheard_then_elsewhere(since: Option<&str>, there: impl Fn(&mut Device, &Fake)) -> Vec<(String, String)> {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w1");
        assert!(a.sync(&Unheard(&wire), Goal::Quiet).is_err());
        if let Some(value) = since {
            a.sign_in("work", value);
        }
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        there(&mut b, &wire);
        wire.set(&b.token, "replaced");
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        a.all()
    }

    fn deletes(b: &mut Device, wire: &Fake) {
        b.files.deleting("work").unwrap();
        b.remove("work".into()).unwrap();
        synced(b.sync(wire, Goal::Full));
    }

    fn signs_in(b: &mut Device, wire: &Fake) {
        b.sign_in("work", "b1");
        synced(b.sync(wire, Goal::Full));
    }

    #[test]
    fn a_sign_in_after_a_lost_first_answer_outlives_what_happens_elsewhere() {
        assert_eq!(unheard_then_elsewhere(Some("w2"), deletes), pairs(&[("work", "w2")]), "deleted elsewhere");
        assert_eq!(unheard_then_elsewhere(Some("w2"), signs_in), pairs(&[("work", "b1"), ("work-2", "w2")]), "newer elsewhere");
        // Nothing since what was sent: that did arrive, and what was done with it elsewhere counts.
        assert_eq!(unheard_then_elsewhere(None, deletes), pairs(&[]));
        assert_eq!(unheard_then_elsewhere(None, signs_in), pairs(&[("work", "b1")]));
    }

    #[test]
    fn a_sign_in_made_while_others_deleted_elsewhere_are_dealt_with_stays() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        // "aaa" is looked at first.
        for (name, id) in [("aaa", "a"), ("zzz", "b")] {
            a.sign_in(name, name);
            fs::write(a.files.root.join(name).join(ID), id.repeat(32)).unwrap();
        }
        synced(a.sync(&wire, Goal::Quiet));
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        for name in ["aaa", "zzz"] {
            b.files.deleting(name).unwrap();
            b.remove(name.into()).unwrap();
        }
        synced(b.sync(&wire, Goal::Full));
        a.sign_in("aaa", "again");
        a.meanwhile = Some(("aaa".into(), Box::new(|a: &Device| a.sign_in("zzz", "just now"))));
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(a.all(), pairs(&[("aaa", "again"), ("zzz", "just now")]));
    }

    #[test]
    fn a_profile_that_stays_after_a_replaced_device_learns_its_answer_was_lost_can_still_be_backed_up() {
        let (wire, data) = (Arc::new(Fake::default()), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w1");
        assert!(a.sync(&Unheard(&wire), Goal::Quiet).is_err());
        wire.set(&a.token, "replaced");
        // The user signs in while the last words are on their way.
        let (touched, web) = (a.touched.clone(), a.files.root.join("work"));
        let files = a.files.clone();
        wire.lie(move |method, _| {
            if method == "PUT" {
                fs::write(web.join(WEB), "w2").unwrap();
                files.note(Some("work"), "l").unwrap();
                touched.lock().unwrap().insert("work".into());
            }
            None
        });
        assert!(matches!(a.sync(&*wire, Goal::Look), Ok(End::Replaced(..))));
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("work", "w2")]));
        wire.honest();
        wire.set(&a.token, "active");
        synced(a.sync(&*wire, Goal::Full));
        let id = a.files.item(Some("work".into())).id;
        assert_eq!(a.signed_in(&id, &a.files.held(Some("work")).unwrap()), "w2");
    }

    #[test]
    fn one_deleted_while_its_newer_copy_is_on_the_way_does_not_stop_the_sync() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "w1");
        synced(a.sync(&wire, Goal::Quiet));
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        signs_in(&mut b, &wire);
        wire.set(&b.token, "replaced");
        wire.set(&a.token, "active");
        a.sign_in("work", "w2");
        let files = a.files.clone();
        wire.lie(move |method, path| {
            if method == "GET" && path.starts_with("/records/") && files.root.join("work").exists() {
                files.deleting("work").unwrap();
                files.discard(Some("work")).unwrap();
            }
            None
        });
        synced(a.sync(&wire, Goal::Full));
        // Changed elsewhere since the version that was deleted: that one is here again.
        assert_eq!(a.all(), pairs(&[("work", "b1")]));
    }

    #[test]
    fn a_waiting_profile_that_stays_after_its_answer_was_lost_can_still_be_opened() {
        let (first, data, wire) = (Fake::default(), account::random(), Arc::new(Fake::default()));
        let mut b = waiting_pair(&first);
        // Another account: it is new there, and still waits. The first answer to it gets lost.
        b.files.move_over(&b.data, &data).unwrap();
        b.data = data;
        wire.login(&b.token, "active");
        assert!(b.sync(&Unheard(&wire), Goal::Quiet).is_err());
        wire.set(&b.token, "replaced");
        // The user takes the pin off while the last words are on their way.
        let (files, touched) = (b.files.clone(), b.touched.clone());
        wire.lie(move |method, _| {
            if method == "PUT" {
                files.note(Some("aaa"), "s").unwrap();
                touched.lock().unwrap().insert("aaa".into());
            }
            None
        });
        assert!(matches!(b.sync(&*wire, Goal::Look), Ok(End::Replaced(..))));
        b.leave().unwrap();
        wire.honest();
        let id = b.files.item(Some("aaa".into())).id;
        let held = b.files.held(Some("aaa")).unwrap();
        assert!(held.waits && account::open_record(&data, &id, held.version, &held.sealed).is_some());
    }

    #[test]
    fn bookmarks_of_another_account_join_the_ones_this_account_has() {
        let wire = Fake::default();
        let mut a = with_bookmarks(&wire);
        let data = a.data;
        let theirs = r#"{"wisp":"1","bookmarks":[["https://b.example","B"],["https://a.example","Theirs"]],"search":"google"}"#;
        wire.kept.lock().unwrap().records.insert(COMMON.into(), (4, account::seal_record(&data, COMMON, 4, theirs), false));
        synced(a.sync(&wire, Goal::Full));
        let there = wire.kept.lock().unwrap().records[COMMON].clone();
        let text = account::open_record(&data, COMMON, there.0, &there.1).unwrap();
        let want = r#"{"wisp":"1","bookmarks":[["https://b.example","B"],["https://a.example","Theirs"]],"home":"https://h.example","search":"google"}"#;
        assert_eq!(record::mark(&text), record::mark(want), "{text}");
        assert_eq!((there.0, bookmarks(&a).is_some()), (5, true));
    }

    #[test]
    fn what_was_never_backed_up_stays_beside_the_accounts_newer_copy() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("work", "signed in offline");
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        b.sign_in("work", "2");
        synced(b.sync(&wire, Goal::Quiet));
        let Ok(End::Replaced(_, left)) = a.sync(&wire, Goal::Look) else { panic!() };
        assert_eq!(names(&left), ["work"], "it stays, and says: log in here again to save that");
        a.leave().unwrap();
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(a.all(), pairs(&[("work", "2"), ("work-2", "signed in offline")]), "both, under two names");
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(wire.alive().len(), 2, "and it is backed up once, not again and again");
    }

    #[test]
    fn a_proxy_given_here_locks_the_accounts_copy_too_when_both_stay() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("work", "signed in offline");
        network::save(&a.files.root.join("work"), &proxy()).unwrap();
        a.files.note(Some("work"), "s").unwrap();
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        b.sign_in("work", "2");
        synced(b.sync(&wire, Goal::Quiet));
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        assert!(network::load_checked(&a.files.root.join("work")).is_err(), "it must not go direct on this device");
        assert_eq!(network::load_checked(&a.files.root.join("work-2")), Ok(proxy()));
    }

    #[test]
    fn a_proxy_given_here_stays_on_the_accounts_copy_however_the_taking_in_is_cut_short() {
        for cut in 0..60 {
            let (wire, data) = (Fake::default(), account::random());
            let mut a = Device::new("a", data).with(&wire, "active");
            a.sign_in("work", "1");
            synced(a.sync(&wire, Goal::Quiet));
            a.sign_in("work", "signed in offline");
            network::save(&a.files.root.join("work"), &proxy()).unwrap();
            a.files.note(Some("work"), "s").unwrap();
            wire.set(&a.token, "replaced");
            let mut b = Device::new("b", data).with(&wire, "active");
            synced(b.sync(&wire, Goal::Full));
            b.sign_in("work", "2");
            synced(b.sync(&wire, Goal::Quiet));
            wire.set(&a.token, "active");
            a.files.fuse.store(cut, SeqCst);
            let done = a.sync(&wire, Goal::Full);
            let open = |a: &Device| a.files.names().into_iter().filter(|n| network::load_checked(&a.files.root.join(n)) == Ok(Proxy::default())).collect::<Vec<_>>();
            assert_eq!(open(&a), Vec::<String>::new(), "goes direct after a cut at {cut}");
            a.files.fuse.store(i64::MAX, SeqCst);
            a.files.empty_trash();
            synced(a.sync(&wire, Goal::Full));
            assert_eq!(open(&a), Vec::<String>::new(), "goes direct after the sync that follows a cut at {cut}");
            let mut logins: Vec<String> = a.all().into_iter().map(|(_, login)| login).collect();
            logins.sort();
            assert_eq!(logins, ["2", "signed in offline"], "cut at {cut}");
            if done.is_ok() {
                return;
            }
        }
        panic!("never got to the end");
    }

    #[test]
    fn a_proxy_whose_move_never_finished_is_heard_of_and_not_taken_off() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        // The proxy is given, and wisp ends before the logins have moved.
        a.files.lock("work").unwrap();
        synced(a.sync(&wire, Goal::Quiet));
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        assert!(network::load_checked(&b.files.root.join("work")).is_err(), "the account never heard of the proxy");
    }

    #[test]
    fn a_name_changed_only_in_its_letters_case_stays_that_name() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        b.files.rename("work", "Work").unwrap();
        b.files.note(Some("Work"), "s").unwrap();
        synced(b.sync(&wire, Goal::Quiet));
        wire.set(&b.token, "replaced");
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(a.all(), pairs(&[("Work", "1")]));
    }

    #[test]
    fn a_new_profile_deleted_as_the_sending_begins_does_not_stop_the_sync() {
        let wire = Fake::default();
        let mut a = Device::new("a", account::random()).with(&wire, "active");
        a.sign_in("work", "1");
        a.meanwhile = Some(("Sending".into(), Box::new(|a: &Device| a.files.discard(Some("work")).unwrap())));
        synced(a.sync(&wire, Goal::Quiet));
        assert!(a.files.names().is_empty() && wire.alive().is_empty());
    }

    #[test]
    fn a_profile_deleted_just_before_it_is_sent_does_not_stop_the_sync() {
        let wire = Fake::default();
        let mut a = Device::new("a", account::random()).with(&wire, "active");
        a.sign_in("work", "1");
        a.gone_after_read = Some("work".into());
        synced(a.sync(&wire, Goal::Quiet));
        assert!(a.files.names().is_empty() && wire.alive().is_empty());
    }

    #[test]
    fn what_was_never_backed_up_outlives_a_deletion_elsewhere() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("work", "1");
        synced(a.sync(&wire, Goal::Quiet));
        a.sign_in("work", "signed in offline");
        wire.set(&a.token, "replaced");
        let mut b = Device::new("b", data).with(&wire, "active");
        synced(b.sync(&wire, Goal::Full));
        b.files.deleting("work").unwrap();
        fs::remove_dir_all(b.files.root.join("work")).unwrap();
        synced(b.sync(&wire, Goal::Quiet));
        wire.set(&a.token, "active");
        synced(a.sync(&wire, Goal::Full));
        assert_eq!(a.all(), pairs(&[("work", "signed in offline")]));
        assert_eq!(wire.alive().len(), 1);
    }

    // ---- broken on purpose, against the real server ----

    /// An account on the local server with the device that made it, or None without a server.
    struct Real {
        wire: account::Net,
        user: String,
        root: account::Root,
        data: Key,
    }

    impl Real {
        fn new() -> Option<(Real, Device)> {
            let wire = account::local_server()?;
            let user = format!("b{}", account::hex_of(&account::random::<8>()));
            // The server only compares what comes of it, so one password's 600,000 rounds do for all.
            static ROOT: std::sync::OnceLock<Key> = std::sync::OnceLock::new();
            let password = account::hex_of(ROOT.get_or_init(account::random));
            let (root, data) = (account::Root::new("broken", &password), account::random());
            let token = account::create(&wire, &account::New { user: &user, root: &root, data: &data, recovery: &account::random(), device: "Mac" }).unwrap();
            let mut a = Device::new("", data);
            a.token = token;
            Some((Real { wire, user, root, data }, a))
        }
        fn login(&self, name: &str) -> Device {
            let mut d = Device::new("", self.data);
            d.token = account::login(&self.wire, &self.user, &self.root, name).unwrap().session;
            d
        }
        fn sync(&self, d: &mut Device, goal: Goal) -> Result<End, Fault> {
            self.over(&self.wire, d, goal)
        }
        fn over(&self, wire: &dyn Wire, d: &mut Device, goal: Goal) -> Result<End, Fault> {
            let (token, data) = (d.token.clone(), d.data);
            Sync { session: Session { wire, user: &self.user, token: &token }, data, desk: d }.run(goal)
        }
        /// The device hears that it was taken over, and goes. What it could not hand over.
        fn hand_over(&self, d: &mut Device) -> Vec<String> {
            let Ok(End::Replaced(_, left)) = self.sync(d, Goal::Look) else { panic!("not replaced") };
            d.leave().unwrap();
            left.into_iter().map(|t| t.name).collect()
        }
    }

    #[test]
    fn hundreds_of_profiles_are_handed_over_on_the_real_server() {
        let Some((real, mut a)) = Real::new() else { return };
        let start = std::time::Instant::now();
        for n in 0..220 {
            a.sign_in(&format!("p{n:03}"), &n.to_string());
        }
        synced(real.sync(&mut a, Goal::Quiet));
        for n in 0..220 {
            a.sign_in(&format!("p{n:03}"), &format!("{n} again"));
        }
        synced(real.sync(&mut a, Goal::Quiet));
        let mut b = real.login("PC");
        assert_eq!(real.hand_over(&mut a), Vec::<String>::new());
        synced(real.sync(&mut b, Goal::Full));
        assert!(a.files.names().is_empty());
        let want: Vec<_> = (0..220).map(|n| (format!("p{n:03}"), format!("{n} again"))).collect();
        assert_eq!(b.all(), want);
        println!("220 profiles up, again, and down: {:.1} s", start.elapsed().as_secs_f32());
    }

    #[test]
    fn a_profile_near_the_limit_goes_there_and_back_and_one_over_it_stays() {
        let Some((real, mut a)) = Real::new() else { return };
        let (fits, over) = (noise(7 * 1024 * 1024, 2), noise(9 * 1024 * 1024, 3));
        a.sign_in("big", &fits);
        synced(real.sync(&mut a, Goal::Quiet));
        let size = a.files.held(Some("big")).unwrap().sealed.len();
        assert!(size > 5 * 1024 * 1024 && size <= account::RECORD_MAX, "{size}");
        a.sign_in("big", &over);
        let Ok(End::Synced(left)) = real.sync(&mut a, Goal::Quiet) else { panic!() };
        assert_eq!(names(&left), ["big"]);
        let mut b = real.login("PC");
        assert_eq!(real.hand_over(&mut a), ["big"]);
        synced(real.sync(&mut b, Goal::Full));
        assert!(b.login("big") == fits);
        assert!(a.login("big") == over, "what is too big stays where it is");
    }

    /// The way to the server, which breaks after so many bytes, both ways counted, and stays broken.
    struct Cut {
        net: account::Net,
        left: Arc<AtomicI64>,
    }

    impl Cut {
        fn new(real: &Real) -> Cut {
            use std::{io::{Read, Write}, net::{Shutdown, TcpListener, TcpStream}};
            let server = real.wire.0.strip_prefix("http://").and_then(|a| a.split('/').next()).unwrap().to_string();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let net = account::Net(format!("http://{}/api/account", listener.local_addr().unwrap()));
            let left = Arc::new(AtomicI64::new(i64::MAX));
            let budget = left.clone();
            std::thread::spawn(move || {
                for near in listener.incoming().flatten() {
                    let Ok(far) = TcpStream::connect(&server) else { continue };
                    for (mut from, mut to) in [(near.try_clone().unwrap(), far.try_clone().unwrap()), (far, near)] {
                        let budget = budget.clone();
                        std::thread::spawn(move || {
                            let mut buf = [0; 4096];
                            while let Ok(n @ 1..) = from.read(&mut buf) {
                                let may = budget.fetch_sub(n as i64, SeqCst).clamp(0, n as i64) as usize;
                                if to.write_all(&buf[..may]).is_err() || may < n {
                                    break;
                                }
                            }
                            let _ = from.shutdown(Shutdown::Both);
                            let _ = to.shutdown(Shutdown::Both);
                        });
                    }
                }
            });
            Cut { net, left }
        }
    }

    /// A device with a profile backed up, one changed since, and one never backed up, which has a proxy.
    fn before_a_backup() -> Option<(Real, Device)> {
        let (real, mut a) = Real::new()?;
        a.sign_in("old", "1");
        a.sign_in("same", "s");
        synced(real.sync(&mut a, Goal::Quiet));
        a.sign_in("old", "2");
        a.sign_in("new", "n");
        network::save(&a.files.root.join("new"), &proxy()).unwrap();
        Some((real, a))
    }

    /// Another device takes over now, whatever happened to the backup before: every last sign-in is on it or
    /// still on the first, one that stayed is named, the proxy holds, and logging in again doubles nothing.
    fn nothing_lost_after(real: &Real, a: &mut Device, at: &str) {
        let mut b = real.login("PC");
        synced(real.sync(&mut b, Goal::Full));
        let left = real.hand_over(a);
        synced(real.sync(&mut b, Goal::Full));
        for (name, value) in [("new", "n"), ("old", "2"), ("same", "s")] {
            let has = |d: &Device| d.files.names().contains(&name.to_string()) && d.login(name) == value;
            assert!(has(a) || has(&b), "{at}: {name} is nowhere");
            assert!(!a.files.names().contains(&name.to_string()) || left.iter().any(|n| n == name), "{at}: {name} stayed without a word");
        }
        for d in [&*a, &b] {
            if d.files.names().contains(&"new".to_string()) {
                assert!(network::load_checked(&d.files.root.join("new")).unwrap() == proxy(), "{at}");
            }
        }
        // The first is logged in again, and backs up.
        a.token = real.login("Mac").token.clone();
        synced(real.sync(a, Goal::Full));
        assert_eq!(a.all(), pairs(&[("new", "n"), ("old", "2"), ("same", "s")]), "{at}");
    }

    #[test]
    fn the_network_cut_at_any_point_of_a_backup_then_taken_over_loses_and_doubles_nothing() {
        let mut cuts = 0;
        for bytes in (0..).step_by(197) {
            let Some((real, mut a)) = before_a_backup() else { return };
            let cut = Cut::new(&real);
            cut.left.store(bytes, SeqCst);
            let end = real.over(&cut.net, &mut a, Goal::Full);
            let whole = cut.left.load(SeqCst) > 0 && matches!(end, Ok(End::Synced(_)));
            nothing_lost_after(&real, &mut a, &format!("cut after {bytes}"));
            cuts += 1;
            if whole {
                break;
            }
        }
        assert!(cuts > 10, "only {cuts}");
        println!("backup cut at {cuts} points");
    }

    #[test]
    fn a_big_profile_cut_off_half_way_up_or_down_is_neither_stored_nor_taken() {
        let Some((real, mut a)) = Real::new() else { return };
        a.sign_in("big", "1");
        synced(real.sync(&mut a, Goal::Quiet));
        let value = noise(5_000_000, 4); // about 3.8 MB packed
        a.sign_in("big", &value);
        let cut = Cut::new(&real);
        cut.left.store(3_000_000, SeqCst);
        assert!(real.over(&cut.net, &mut a, Goal::Quiet).is_err());
        assert_eq!(a.files.unsaved(), ["big"]);
        synced(real.sync(&mut a, Goal::Quiet)); // the server still has version 1, and takes this as 2
        let mut b = real.login("PC");
        real.hand_over(&mut a);
        cut.left.store(3_000_000, SeqCst);
        assert!(real.over(&cut.net, &mut b, Goal::Full).is_err());
        assert!(b.files.names().is_empty(), "half a profile is none");
        synced(real.sync(&mut b, Goal::Full));
        assert_eq!(b.login("big"), value);
    }

    /// The server's way, until wisp is killed: after so many steps of disk and network together, and
    /// also with a request that arrived and whose answer did not.
    struct Killed<'a>(&'a account::Net, Arc<AtomicI64>);

    impl Wire for Killed<'_> {
        fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], most: usize) -> Result<(u16, Vec<u8>), String> {
            if self.1.fetch_sub(1, SeqCst) <= 0 {
                return Err("killed".into());
            }
            let said = self.0.send(method, path, headers, body, most);
            if self.1.fetch_sub(1, SeqCst) <= 0 { Err("killed".into()) } else { said }
        }
    }

    #[test]
    fn killed_at_any_step_of_a_backup_on_the_real_server_nothing_is_lost() {
        for steps in 0.. {
            let Some((real, mut a)) = before_a_backup() else { return };
            let fuse = Arc::new(AtomicI64::new(steps));
            a.files.fuse = fuse.clone();
            let done = real.over(&Killed(&real.wire, fuse.clone()), &mut a, Goal::Full);
            let whole = matches!(done, Ok(End::Synced(_))) && fuse.load(SeqCst) > 0;
            // wisp starts again.
            fuse.store(i64::MAX, SeqCst);
            a.files.empty_trash();
            a.files.wake();
            nothing_lost_after(&real, &mut a, &format!("killed after {steps}"));
            if whole {
                println!("backup killed at {steps} places");
                break;
            }
        }
    }

    #[test]
    fn another_device_logs_in_while_this_one_is_backing_up() {
        let Some((real, mut a)) = Real::new() else { return };
        a.sign_in("work", "1");
        synced(real.sync(&mut a, Goal::Quiet));
        a.sign_in("work", "2");
        let (url, user, root) = (real.wire.0.clone(), real.user.clone(), real.root.clone());
        a.meanwhile = Some(("work".into(), Box::new(move |_: &Device| {
            account::login(&account::Net(url), &user, &root, "PC").unwrap();
        })));
        let Ok(End::Replaced(_, left)) = real.sync(&mut a, Goal::Full) else { panic!("it went on as if nothing happened") };
        assert_eq!(names(&left), ["work"], "it was not sent, and stays");
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("work", "2")]));
        let mut b = real.login("iPhone");
        synced(real.sync(&mut b, Goal::Full));
        assert_eq!(b.all(), pairs(&[("work", "1")]), "the last backup");
    }

    #[test]
    fn two_devices_logging_in_at_the_same_moment_lose_and_double_nothing() {
        for round in 0..5 {
            let Some((real, mut a)) = Real::new() else { return };
            a.sign_in("of-a", "a");
            synced(real.sync(&mut a, Goal::Quiet));
            // Both have a profile of their own from before the account.
            let tokens: Vec<String> = std::thread::scope(|threads| {
                let all: Vec<_> = ["PC", "iPhone"].map(|name| threads.spawn(|| real.login(name).token.clone())).into_iter().collect();
                all.into_iter().map(|t| t.join().unwrap()).collect()
            });
            let mut two: Vec<Device> = tokens.into_iter().zip(["of-b", "of-c"]).map(|(token, name)| {
                let mut d = Device::new("", real.data);
                d.token = token;
                d.sign_in(name, name);
                d
            }).collect();
            assert_eq!(real.hand_over(&mut a), Vec::<String>::new(), "round {round}");
            let mut active = Vec::new();
            for d in &mut two {
                match real.sync(d, Goal::Full) {
                    Ok(End::Synced(left)) if left.is_empty() => active.push(true),
                    Ok(End::Replaced(_, left)) if left.is_empty() => {
                        d.leave().unwrap();
                        active.push(false);
                    }
                    other => panic!("round {round}: {other:?}"),
                }
            }
            assert_eq!(active.iter().filter(|a| **a).count(), 1, "round {round}");
            let winner = active.iter().position(|a| *a).unwrap();
            synced(real.sync(&mut two[winner], Goal::Full));
            assert!(a.files.names().is_empty() && two[1 - winner].files.names().is_empty(), "round {round}");
            assert_eq!(two[winner].all(), pairs(&[("of-a", "a"), ("of-b", "of-b"), ("of-c", "of-c")]), "round {round}");
        }
    }

    #[test]
    #[ignore = "design: the server remembers 10 replaced devices (OLD_SESSIONS); one older than that gets a 401 and keeps its profiles, in use on both"]
    fn a_device_that_was_away_for_many_logins_still_learns_that_it_was_taken_over() {
        let Some((real, mut a)) = Real::new() else { return };
        a.sign_in("work", "w");
        synced(real.sync(&mut a, Goal::Quiet));
        for _ in 0..15 {
            real.login("PC");
        }
        assert!(matches!(real.sync(&mut a, Goal::Look), Ok(End::Replaced(..))));
    }

    #[test]
    #[ignore = "design: a profile missing from GET /records is sent again as a new one, so an old list doubles it"]
    fn an_old_list_of_records_does_not_double_a_profile() {
        let (wire, data) = (Fake::default(), account::random());
        let mut a = Device::new("a", data).with(&wire, "active");
        a.sign_in("one", "1");
        synced(a.sync(&wire, Goal::Quiet));
        let old = wire.answer("GET", "/records", &[("Authorization", &format!("Bearer {}", a.token))], b"");
        a.sign_in("two", "2");
        synced(a.sync(&wire, Goal::Quiet));
        wire.lie(move |method, path| (method == "GET" && path == "/records").then(|| Ok((200, old.1.clone().into_bytes()))));
        let _ = a.sync(&wire, Goal::Quiet);
        wire.honest();
        assert_eq!(wire.alive().len(), 2);
    }

    /// Two devices against `site/worker/dev.sh`; without it running this only says so.
    #[test]
    fn two_devices_and_the_real_server() {
        let Some(wire) = account::local_server() else { return };
        let user = format!("s{}", account::hex_of(&account::random::<6>()));
        let (root, data) = (account::Root::new(&user, "correct horse"), account::random());
        let token = account::create(&wire, &account::New { user: &user, root: &root, data: &data, recovery: &account::random(), device: "Mac" }).unwrap();
        let run = |d: &mut Device, goal| {
            let token = d.token.clone();
            Sync { session: Session { wire: &wire, user: &user, token: &token }, data, desk: d }.run(goal)
        };
        let mut a = Device::new("", data);
        a.token = token;
        for name in ["one", "two", "three"] {
            a.sign_in(name, name);
        }
        network::save(&a.files.root.join("two"), &proxy()).unwrap();
        synced(run(&mut a, Goal::Full));
        a.sign_in("one", "one again");
        a.files.deleting("three").unwrap();
        a.remove("three".into()).unwrap();

        let login = account::login(&wire, &user, &root, "PC").unwrap();
        let mut b = Device::new("", data);
        b.token = login.session;
        b.sign_in("two", "of b");
        a.sign_in("late", "l"); // made offline, before it heard
        synced(run(&mut b, Goal::Full));
        // It had not backed up "one again" and the deletion: the first stays, and is named.
        assert!(matches!(run(&mut a, Goal::Look), Ok(End::Replaced(Some(o), t)) if o.device == "PC" && names(&t) == ["one"]));
        a.leave().unwrap();
        assert_eq!(a.all(), pairs(&[("one", "one again")]));
        synced(run(&mut b, Goal::Full));
        assert_eq!(b.all(), pairs(&[("late", "l"), ("one", "one"), ("three", "three"), ("two", "two"), ("two-2", "of b")]));
        assert!(network::load_checked(&b.files.root.join("two")).unwrap() == proxy());
        Session { wire: &wire, user: &user, token: &b.token }.erase(&root).unwrap();
        assert_eq!(run(&mut b, Goal::Full), Err(Fault::LoggedOut));
        assert_eq!(b.all().len(), 5, "the account is gone, what is here is not");
    }

    /// The same against `site/worker/dev.sh`, by a password change and by the recovery code.
    #[test]
    fn a_device_shut_out_by_the_real_server_keeps_all_it_had_not_sent() {
        struct NoPut<'a>(&'a dyn Wire);
        impl Wire for NoPut<'_> {
            fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], most: usize) -> Say {
                if method == "PUT" { Err("The connection to the server was lost.".into()) } else { self.0.send(method, path, headers, body, most) }
            }
        }
        let Some(wire) = account::local_server() else { return };
        for by_code in [false, true] {
            let user = format!("s{}", account::hex_of(&account::random::<6>()));
            let (root, newer, data, code) = (account::Root::new(&user, "correct horse"), account::Root::new(&user, "a new password"), account::random(), account::random());
            let token = account::create(&wire, &account::New { user: &user, root: &root, data: &data, recovery: &code, device: "Mac" }).unwrap();
            let run = |d: &mut Device, wire: &dyn Wire, goal| {
                let token = d.token.clone();
                Sync { session: Session { wire, user: &user, token: &token }, data, desk: d }.run(goal)
            };
            let mut a = Device::new("", data);
            a.token = token;
            a.sign_in("same", "s");
            a.sign_in("work", "1");
            synced(run(&mut a, &wire, Goal::Full));
            a.sign_in("work", "2");
            a.sign_in("draft", "d");
            assert!(run(&mut a, &NoPut(&wire), Goal::Full).is_err());
            assert!(a.files.item(Some("draft".into())).sending.is_some());

            let b = if by_code {
                account::recover(&wire, &user, &code, &newer, "PC").unwrap().0.session
            } else {
                let b = account::login(&wire, &user, &root, "PC").unwrap().session;
                let there = Session { wire: &wire, user: &user, token: &b };
                there.password(&root, &newer, &data).unwrap();
                b
            };
            assert!(matches!(run(&mut a, &wire, Goal::Look), Ok(End::Replaced(Some(o), t)) if o.device == "PC" && t.iter().map(|t| t.name.as_str()).eq(["draft", "work"])));
            a.leave().unwrap();
            assert_eq!(a.all(), pairs(&[("draft", "d"), ("work", "2")]));
            let there = Session { wire: &wire, user: &user, token: &b };
            assert_eq!(there.records().unwrap().len(), 2, "nothing got in");
            there.release().unwrap();

            a.token = account::login(&wire, &user, &newer, "Mac").unwrap().session;
            synced(run(&mut a, &wire, Goal::Full));
            assert_eq!(a.all(), pairs(&[("draft", "d"), ("same", "s"), ("work", "2")]));
            Session { wire: &wire, user: &user, token: &a.token }.erase(&newer).unwrap();
        }
    }
}
