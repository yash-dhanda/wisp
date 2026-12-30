//! The data stores of a throwaway run (`--bench`, `--selftest`, `--apptest`). WebKit keeps a
//! profile's site data outside its folder, so removing the run's temp folder leaves it behind.
//! Every id `crate::store_id` makes in such a run goes into a ledger file of the run's own; the
//! run removes those stores at its end, and those of an earlier run that was killed before it
//! could. The app itself never calls `track`, so no real profile's store is ever listed.

use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use wry::{WebView, WebViewExtDarwin};

/// This run's ledger: 16 bytes per id. Unset in the app itself and in `cargo test`.
static LEDGER: OnceLock<PathBuf> = OnceLock::new();
/// A ledger's file name in the temp folder: this, then the run's process id.
const PREFIX: &str = "wisp-stores-";

/// This is a throwaway run. Call before it makes any profile.
pub fn track() {
    let _ = LEDGER.set(std::env::temp_dir().join(format!("{PREFIX}{}", std::process::id())));
}

/// `store_id` made a new id. Written before any webview uses it, so a killed run loses none.
pub fn made(id: &[u8; 16]) {
    if let Some(file) = LEDGER.get() {
        let ledger = fs::OpenOptions::new().create(true).append(true).open(file);
        if let Err(e) = ledger.and_then(|mut f| f.write_all(id)) {
            eprintln!("wisp: a data store of this run will be left behind ({}: {e})", file.display());
        }
    }
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn stop(signal: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
    // SAFETY: `signal` may be called from a handler. A second one ends the process at once.
    unsafe { libc::signal(signal, libc::SIG_DFL) };
}

/// Have Ctrl+C and `kill` only raise `stop_asked`, so the run can end in order.
pub fn catch_stop() {
    let handler = stop as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler only does things that are allowed in one.
    unsafe {
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
    }
}

pub fn stop_asked() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// The ledgers in `dir` that run `me` should see to: its own, and those of runs no longer alive.
fn ledgers(dir: &Path, me: u32) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let pid = name.to_str().and_then(|n| n.strip_prefix(PREFIX)?.parse::<i32>().ok());
            pid.is_some_and(|pid| pid > 0 && (pid as u32 == me || gone(pid)))
        })
        .map(|entry| entry.path())
        .collect()
}

/// Whether there is no process `pid`. Any other answer, such as not being allowed to signal it,
/// means it is there.
fn gone(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 sends nothing; it only asks about the process.
    let asked = unsafe { libc::kill(pid, 0) };
    asked != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

fn read(ledger: &Path) -> Vec<[u8; 16]> {
    fs::read(ledger).unwrap_or_default().chunks_exact(16).filter_map(|id| id.try_into().ok()).collect()
}

/// The removal of the listed stores, a step at a time so the event loop keeps turning.
pub struct Removal {
    left: Arc<Mutex<BTreeSet<[u8; 16]>>>,
    ledgers: Vec<PathBuf>,
    asked: Option<Instant>,
    end: Instant,
}

impl Removal {
    /// Drop every webview of the run first: WebKit keeps a store that one still holds.
    pub fn new() -> Self {
        super::proxy::let_go_all();
        let ledgers = ledgers(&std::env::temp_dir(), std::process::id());
        let left = ledgers.iter().flat_map(|file| read(file)).collect();
        Self { left: Arc::new(Mutex::new(left)), ledgers, asked: None, end: Instant::now() + Duration::from_secs(20) }
    }

    /// Ask WebKit, again every half second, for those still there. True once all are gone, or
    /// after 20 s, when the ledgers keep the rest for the next throwaway run. Call on the main
    /// thread, and again after the main loop has turned: that is where the answers arrive.
    pub fn done(&mut self) -> bool {
        let left = self.left.lock().unwrap().clone(); // unlocked before asking, in case an answer comes straight back
        if left.is_empty() || Instant::now() >= self.end {
            self.close(&left);
            return true;
        }
        if self.asked.is_none_or(|t| t.elapsed() >= Duration::from_millis(500)) {
            self.asked = Some(Instant::now());
            for id in left {
                let left = self.left.clone();
                WebView::remove_data_store(&id, move |done| {
                    if done.is_ok() {
                        left.lock().unwrap().remove(&id);
                    }
                });
            }
        }
        false
    }

    fn close(&self, left: &BTreeSet<[u8; 16]>) {
        for file in &self.ledgers {
            let kept: Vec<u8> = read(file).into_iter().filter(|id| left.contains(id)).flatten().collect();
            let _ = if kept.is_empty() { fs::remove_file(file) } else { fs::write(file, kept) };
        }
        if !left.is_empty() {
            eprintln!("wisp: {} data store(s) could not be removed; the next test run tries again", left.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PREFIX, ledgers};
    use std::fs;

    #[test]
    fn a_run_takes_its_own_ledger_and_dead_runs_ones_only() {
        let dir = std::env::temp_dir().join(format!("wisp-ledger-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut ended = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        ended.wait().unwrap();
        let (me, live, dead) = (std::process::id(), 1, ended.id()); // 1: launchd, always alive
        for name in [format!("{PREFIX}{me}"), format!("{PREFIX}{live}"), format!("{PREFIX}{dead}"), format!("{PREFIX}0"), "other".into()] {
            fs::write(dir.join(name), []).unwrap();
        }
        let mut found = ledgers(&dir, me);
        found.sort();
        let mut want = vec![dir.join(format!("{PREFIX}{me}")), dir.join(format!("{PREFIX}{dead}"))];
        want.sort();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, want);
    }
}
