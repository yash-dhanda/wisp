//! How much data each profile's pages move. Portable: no platform code, std only.
//!
//! `Traffic` is the live counter the relay (see `relay.rs`) feeds from its pump threads: bytes per
//! profile and per site since wisp started, both directions, as they went over the wire (secure
//! sites are counted encrypted, as a proxy bills them). `Ledger` is what the app keeps on top of
//! it: each profile's all-time total, in a file called `data` inside the profile's own folder, and
//! the grand total over every profile ever, in `.data_total` under the profile root.
//!
//! The grand total keeps what deleted profiles used: deleting a profile takes its folder, and so
//! its own total, but its bytes stay in the grand total.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// A profile's own all-time total: a decimal number, in the profile's folder.
const FILE: &str = "data";
/// The grand total: a decimal number, under the profile root.
const GRAND: &str = ".data_total";
/// How often changed totals are written, at most (they are also written when a profile sleeps, is
/// deleted, or wisp quits).
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// Sites told apart per profile. Past it the rest are counted together, so a page that opens
/// thousands of different hosts cannot grow the table without bound.
const MAX_SITES: usize = 500;
const OTHER: &str = "other sites";

/// A host reduced to the name people know a site by: `cdn.images.example.com` is `example.com`, and
/// `news.bbc.co.uk` is `bbc.co.uk`. An address stays whole. This is a rule of thumb, not the public
/// suffix list: a few unusual domains group a little wide or narrow.
pub fn site(host: &str) -> String {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.contains(':') || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return host; // an address: its pieces mean nothing
    }
    let labels: Vec<&str> = host.split('.').collect();
    let n = labels.len();
    if n <= 2 {
        return host;
    }
    // example.co.uk, example.com.au: a two-letter country code under a generic second level.
    let generic = matches!(labels[n - 2], "co" | "com" | "org" | "net" | "gov" | "edu" | "ac" | "or" | "ne" | "go");
    let keep = if labels[n - 1].len() == 2 && generic { 3 } else { 2 };
    labels[n - keep..].join(".")
}

#[derive(Default)]
struct Profile {
    bytes: AtomicU64,
    sites: Mutex<HashMap<String, Arc<AtomicU64>>>,
}

/// Bytes moved, per profile (by the id the relay knows it by) and per site, since wisp started.
/// Safe to use from any thread.
#[derive(Default)]
pub struct Traffic {
    profiles: Mutex<HashMap<String, Arc<Profile>>>,
    changed: Arc<AtomicBool>,
}

/// Where one connection's bytes go: its profile's total and its site's. Cheap to clone and to add
/// to (two atomic additions and a flag), so the pump threads call it on every chunk.
#[derive(Clone)]
pub struct Counter {
    profile: Arc<Profile>,
    site: Arc<AtomicU64>,
    changed: Arc<AtomicBool>,
}

impl Counter {
    pub fn add(&self, n: u64) {
        if n > 0 {
            self.profile.bytes.fetch_add(n, Relaxed);
            self.site.fetch_add(n, Relaxed);
            self.changed.store(true, Relaxed);
        }
    }
}

impl Traffic {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// The counter for a connection of `profile` to `host`. Looked up once per connection.
    pub fn counter(&self, profile: &str, host: &str) -> Counter {
        let p = self.profiles.lock().unwrap().entry(profile.to_string()).or_default().clone();
        let key = site(host);
        let site = {
            let mut sites = p.sites.lock().unwrap();
            let key = if sites.len() >= MAX_SITES && !sites.contains_key(&key) { OTHER.to_string() } else { key };
            sites.entry(key).or_default().clone()
        };
        Counter { profile: p, site, changed: self.changed.clone() }
    }

    fn profile(&self, id: &str) -> Option<Arc<Profile>> {
        self.profiles.lock().unwrap().get(id).cloned()
    }

    /// Bytes this run for a profile.
    pub fn session(&self, id: &str) -> u64 {
        self.profile(id).map_or(0, |p| p.bytes.load(Relaxed))
    }

    /// Bytes this run for every profile counted so far, forgotten ones excepted.
    pub fn session_all(&self) -> u64 {
        self.profiles.lock().unwrap().values().map(|p| p.bytes.load(Relaxed)).sum()
    }

    /// This run's biggest sites for a profile, largest first.
    pub fn top(&self, id: &str, limit: usize) -> Vec<(String, u64)> {
        let Some(p) = self.profile(id) else { return Vec::new() };
        let mut all: Vec<(String, u64)> = p.sites.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.load(Relaxed))).collect();
        all.retain(|(_, n)| *n > 0);
        all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        all.truncate(limit);
        all
    }

    /// Stop counting for a profile (it was deleted). Returns the bytes it had this run.
    pub fn forget(&self, id: &str) -> u64 {
        self.profiles.lock().unwrap().remove(id).map_or(0, |p| p.bytes.load(Relaxed))
    }

    /// Whether anything was counted since the last call.
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Relaxed)
    }
}

#[cfg(any(target_os = "macos", test))]
/// A profile's id as the relay and the counters know it: 32 lower-case hex digits.
pub fn id_hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// A number kept in a file; 0 if there is no file or it is not a number.
fn read_number(path: &Path) -> u64 {
    fs::read_to_string(path).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

/// Written so a reader sees the old number or the new one, never half of it. A folder that is
/// gone stays gone: this only creates the file, never the folder around it.
fn write_number(path: &Path, n: u64) -> io::Result<()> {
    crate::network::write_atomic(path, format!("{n}\n").as_bytes(), false)
}

struct Entry {
    /// The counters' keys this run (its data stores); the last one is the one it has now.
    ids: Vec<String>,
    dir: PathBuf,
    /// What earlier runs used, read from `data` when the profile was first seen.
    base: u64,
    /// The total last written, so only a changed one is written again.
    saved: u64,
}

/// All-time totals: read at start, written as they change. Keyed by profile name. Main thread only
/// (the counters underneath are shared, this is not).
pub struct Ledger {
    traffic: Arc<Traffic>,
    root: PathBuf,
    /// Bytes of earlier runs over every profile, deleted ones too, as read at start.
    grand_base: u64,
    /// What profiles deleted during this run had used by then.
    gone: u64,
    grand_saved: u64,
    entries: HashMap<String, Entry>,
    last_save: Instant,
    every: Duration,
}

impl Ledger {
    pub fn open(root: &Path, traffic: Arc<Traffic>) -> Self {
        let grand_base = read_number(&root.join(GRAND));
        Self {
            traffic,
            root: root.to_path_buf(),
            grand_base,
            gone: 0,
            grand_saved: grand_base,
            entries: HashMap::new(),
            last_save: Instant::now(),
            every: SAVE_EVERY,
        }
    }

    #[cfg(any(target_os = "macos", test))]
    /// Start keeping the profile `name` (its folder `dir`, counted under `id`). Calling it again
    /// only updates the folder.
    pub fn track(&mut self, name: &str, id: &str, dir: &Path) {
        if let Some(e) = self.entries.get_mut(name) {
            e.dir = dir.to_path_buf();
            if !e.ids.iter().any(|i| i == id) {
                e.ids.push(id.to_string());
            }
            return;
        }
        let base = read_number(&dir.join(FILE));
        self.entries.insert(name.to_string(), Entry { ids: vec![id.to_string()], dir: dir.to_path_buf(), base, saved: base });
    }

    /// The profile was renamed and its folder moved (the `data` file with it): its counts follow.
    pub fn rename(&mut self, old: &str, new: &str, dir: &Path) {
        if let Some(mut e) = self.entries.remove(old) {
            e.dir = dir.to_path_buf();
            self.entries.insert(new.to_string(), e);
        }
    }

    /// The profile is being deleted, its folder with it: what it used this run stays in the grand total.
    pub fn delete(&mut self, name: &str) {
        if let Some(e) = self.entries.remove(name) {
            self.gone += e.ids.iter().map(|id| self.traffic.forget(id)).sum::<u64>();
            self.save_grand();
        }
    }

    fn ran(&self, e: &Entry) -> u64 {
        e.ids.iter().map(|id| self.traffic.session(id)).sum()
    }

    #[cfg(test)]
    /// Bytes this run.
    pub fn session(&self, name: &str) -> u64 {
        self.entries.get(name).map_or(0, |e| self.ran(e))
    }

    #[cfg(test)]
    /// Bytes over every run, this one included.
    pub fn total(&self, name: &str) -> u64 {
        self.entries.get(name).map_or(0, |e| e.base + self.ran(e))
    }

    /// This run's biggest sites for the profile.
    pub fn top(&self, name: &str, limit: usize) -> Vec<(String, u64)> {
        let Some(e) = self.entries.get(name) else { return Vec::new() };
        let mut sites: HashMap<String, u64> = HashMap::new();
        for (site, n) in e.ids.iter().flat_map(|id| self.traffic.top(id, usize::MAX)) {
            *sites.entry(site).or_default() += n;
        }
        let mut all: Vec<_> = sites.into_iter().collect();
        all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        all.truncate(limit);
        all
    }

    /// (name, bytes this run, bytes over every run) of the profiles that have moved any, by name.
    pub fn counts(&self) -> Vec<(String, u64, u64)> {
        let mut all: Vec<_> = self
            .entries
            .iter()
            .map(|(name, e)| {
                let session = self.ran(e);
                (name.clone(), session, e.base + session)
            })
            .filter(|(_, _, total)| *total > 0)
            .collect();
        all.sort();
        all
    }

    /// Bytes this run over every profile, deleted ones included.
    pub fn grand_session(&self) -> u64 {
        self.gone + self.traffic.session_all()
    }

    /// Bytes over every run and every profile ever, deleted ones included.
    pub fn grand_total(&self) -> u64 {
        self.grand_base + self.grand_session()
    }

    /// Write what changed, if it has been `SAVE_EVERY` since the last time. Cheap to call often.
    pub fn save_if_due(&mut self) {
        if self.last_save.elapsed() >= self.every {
            self.save_all();
        }
    }

    /// Write every changed total now (a profile sleeps, wisp quits).
    pub fn save_all(&mut self) {
        self.last_save = Instant::now();
        for name in self.entries.keys().cloned().collect::<Vec<_>>() {
            self.save(&name);
        }
        self.save_grand();
    }

    /// Write one profile's total if it changed. A failed write is tried again next time.
    pub fn save(&mut self, name: &str) {
        let Some(total) = self.entries.get(name).map(|e| e.base + self.ran(e)) else { return };
        let Some(e) = self.entries.get_mut(name) else { return };
        if total != e.saved && write_number(&e.dir.join(FILE), total).is_ok() {
            e.saved = total;
        }
    }

    fn save_grand(&mut self) {
        let total = self.grand_total();
        if total != self.grand_saved && write_number(&self.root.join(GRAND), total).is_ok() {
            self.grand_saved = total;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    /// A folder of its own under the temp dir, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!("wisp-traffic-{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn sub(&self, name: &str) -> PathBuf {
            let dir = self.0.join(name);
            fs::create_dir_all(&dir).unwrap();
            dir
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_site_is_the_name_people_know_it_by() {
        for (host, want) in [
            ("example.com", "example.com"),
            ("www.example.com", "example.com"),
            ("a.b.c.example.com", "example.com"),
            ("EXAMPLE.com.", "example.com"),
            ("news.bbc.co.uk", "bbc.co.uk"),
            ("shop.example.com.au", "example.com.au"),
            ("localhost", "localhost"),
            ("127.0.0.1", "127.0.0.1"),
            ("[2001:db8::1]", "2001:db8::1"),
            ("2001:db8::1", "2001:db8::1"),
            ("", ""),
        ] {
            assert_eq!(site(host), want, "{host}");
        }
    }

    #[test]
    fn it_counts_per_profile_and_per_site() {
        let t = Traffic::new();
        t.counter("a", "cdn.example.com").add(300);
        t.counter("a", "www.example.com").add(200);
        t.counter("a", "ads.tracker.net").add(50);
        t.counter("b", "example.com").add(7);
        t.counter("a", "x.com").add(0); // nothing moved: nothing counted
        assert_eq!(t.session("a"), 550);
        assert_eq!(t.session("b"), 7);
        assert_eq!(t.session("nobody"), 0);
        assert_eq!(t.session_all(), 557);
        assert_eq!(t.top("a", 20), vec![("example.com".to_string(), 500), ("tracker.net".to_string(), 50)]);
        assert_eq!(t.top("a", 1).len(), 1);
        assert!(t.top("nobody", 5).is_empty());
    }

    #[test]
    fn past_the_site_limit_the_rest_are_counted_together() {
        let t = Traffic::new();
        for i in 0..MAX_SITES + 50 {
            t.counter("p", &format!("site{i}.example")).add(1);
        }
        assert_eq!(t.session("p"), (MAX_SITES + 50) as u64, "the profile's total misses nothing");
        let top = t.top("p", 10_000);
        assert_eq!(top.len(), MAX_SITES + 1);
        assert_eq!(top.iter().find(|(n, _)| n == OTHER).map(|(_, b)| *b), Some(50));
        t.counter("p", "site0.example").add(5); // a site already known keeps its own line
        assert_eq!(t.top("p", 2), vec![(OTHER.to_string(), 50), ("site0.example".to_string(), 6)]);
    }

    #[test]
    fn changes_are_reported_once() {
        let t = Traffic::new();
        assert!(!t.take_changed());
        t.counter("p", "a.com").add(1);
        assert!(t.take_changed());
        assert!(!t.take_changed());
    }

    #[test]
    fn totals_survive_a_restart_in_the_profile_folder() {
        let root = Dir::new();
        let dir = root.sub("work");
        let traffic = Traffic::new();
        let mut ledger = Ledger::open(&root.0, traffic.clone());
        ledger.track("work", "id1", &dir);
        traffic.counter("id1", "example.com").add(1000);
        assert_eq!((ledger.session("work"), ledger.total("work")), (1000, 1000));
        ledger.save_all();
        assert_eq!(fs::read_to_string(dir.join("data")).unwrap().trim(), "1000");
        assert!(!dir.join("data.tmp").exists(), "no half-written file is left");
        assert_eq!(fs::read_to_string(root.0.join(".data_total")).unwrap().trim(), "1000");

        // Next run: a new counter, the same folder. The old total is the base.
        let traffic = Traffic::new();
        let mut ledger = Ledger::open(&root.0, traffic.clone());
        ledger.track("work", "id9", &dir); // its id may differ between runs
        assert_eq!((ledger.session("work"), ledger.total("work")), (0, 1000));
        assert_eq!((ledger.grand_session(), ledger.grand_total()), (0, 1000));
        traffic.counter("id9", "example.com").add(234);
        assert_eq!((ledger.session("work"), ledger.total("work")), (234, 1234));
        assert_eq!((ledger.grand_session(), ledger.grand_total()), (234, 1234));
        ledger.save_all();
        assert_eq!(fs::read_to_string(dir.join("data")).unwrap().trim(), "1234");
        assert_eq!(fs::read_to_string(root.0.join(".data_total")).unwrap().trim(), "1234");
    }

    #[test]
    fn saving_is_throttled_but_a_forced_save_is_not() {
        let root = Dir::new();
        let dir = root.sub("p");
        let traffic = Traffic::new();
        let mut ledger = Ledger::open(&root.0, traffic.clone());
        ledger.track("p", "id", &dir);
        traffic.counter("id", "a.com").add(10);
        ledger.save_if_due(); // opened a moment ago: not yet
        assert!(!dir.join("data").exists());
        ledger.every = Duration::ZERO;
        ledger.save_if_due();
        assert_eq!(fs::read_to_string(dir.join("data")).unwrap().trim(), "10");
        // Unchanged totals are not written again: remove the file, and it stays removed.
        fs::remove_file(dir.join("data")).unwrap();
        ledger.save_if_due();
        assert!(!dir.join("data").exists());
        traffic.counter("id", "a.com").add(1);
        ledger.every = Duration::from_secs(3600);
        ledger.save("p"); // a profile going to sleep is written at once
        assert_eq!(fs::read_to_string(dir.join("data")).unwrap().trim(), "11");
    }

    #[test]
    fn a_renamed_profile_keeps_its_counts_and_its_total() {
        let root = Dir::new();
        let old = root.sub("old");
        let traffic = Traffic::new();
        let mut ledger = Ledger::open(&root.0, traffic.clone());
        ledger.track("old", "id", &old);
        traffic.counter("id", "a.com").add(500);
        ledger.save_all();
        let new = root.0.join("new");
        fs::rename(&old, &new).unwrap(); // the folder carries `data` along
        ledger.rename("old", "new", &new);
        assert_eq!((ledger.session("old"), ledger.total("old")), (0, 0));
        assert_eq!((ledger.session("new"), ledger.total("new")), (500, 500));
        traffic.counter("id", "a.com").add(5);
        ledger.save_all();
        assert_eq!(fs::read_to_string(new.join("data")).unwrap().trim(), "505");
        assert!(!old.exists(), "nothing is written back under the old name");
        let mut next = Ledger::open(&root.0, Traffic::new());
        next.track("new", "id2", &new);
        assert_eq!(next.total("new"), 505);
    }

    #[test]
    fn a_profile_that_moved_to_another_store_keeps_counting() {
        let root = Dir::new();
        let dir = root.sub("p");
        let traffic = Traffic::new();
        let mut ledger = Ledger::open(&root.0, traffic.clone());
        ledger.track("p", "old", &dir);
        traffic.counter("old", "a.com").add(3);
        ledger.track("p", "new", &dir);
        traffic.counter("new", "a.com").add(4);
        assert_eq!((ledger.session("p"), ledger.total("p")), (7, 7));
        assert_eq!(ledger.top("p", 5), vec![("a.com".to_string(), 7)]);
    }

    #[test]
    fn a_deleted_profile_is_gone_but_its_bytes_stay_in_the_grand_total() {
        let root = Dir::new();
        let (keep, drop_dir) = (root.sub("keep"), root.sub("drop"));
        let traffic = Traffic::new();
        let mut ledger = Ledger::open(&root.0, traffic.clone());
        ledger.track("keep", "k", &keep);
        ledger.track("drop", "d", &drop_dir);
        traffic.counter("k", "a.com").add(100);
        traffic.counter("d", "b.com").add(40);
        assert_eq!(ledger.grand_total(), 140);
        ledger.save_all();
        fs::remove_dir_all(&drop_dir).unwrap();
        ledger.delete("drop");
        assert_eq!(ledger.total("drop"), 0);
        assert!(ledger.counts().iter().all(|(name, ..)| name != "drop"));
        assert_eq!((ledger.grand_session(), ledger.grand_total()), (140, 140), "what it used still counts");
        ledger.save_all();
        assert!(!drop_dir.exists(), "saving does not bring the folder back");
        let next = Ledger::open(&root.0, Traffic::new());
        assert_eq!(next.grand_total(), 140, "and so does the file");
        assert_eq!(traffic.session_all(), 100);
    }

    #[test]
    fn a_damaged_or_missing_file_means_nothing_was_counted_before() {
        let root = Dir::new();
        let dir = root.sub("p");
        fs::write(dir.join("data"), "lots\n").unwrap();
        fs::write(root.0.join(".data_total"), "").unwrap();
        let mut ledger = Ledger::open(&root.0, Traffic::new());
        ledger.track("p", "id", &dir);
        assert_eq!((ledger.total("p"), ledger.grand_total()), (0, 0));
        let other = root.sub("q");
        ledger.track("q", "id2", &other);
        assert_eq!(ledger.total("q"), 0);
    }

    #[test]
    fn counts_lists_only_profiles_that_moved_data() {
        let root = Dir::new();
        let traffic = Traffic::new();
        let mut ledger = Ledger::open(&root.0, traffic.clone());
        for name in ["b", "a", "quiet"] {
            ledger.track(name, name, &root.sub(name));
        }
        traffic.counter("a", "x.com").add(3);
        fs::write(root.0.join("b").join("data"), "10").unwrap();
        let mut ledger2 = Ledger::open(&root.0, traffic);
        for name in ["b", "a", "quiet"] {
            ledger2.track(name, name, &root.0.join(name));
        }
        assert_eq!(ledger2.counts(), vec![("a".to_string(), 3, 3), ("b".to_string(), 0, 10)]);
    }
}
