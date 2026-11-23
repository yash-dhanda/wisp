//! Keeping background profiles cheap on macOS: hidden ones stop playing media (the script is
//! shared, see `crate::quiet_media`), and a profile that goes to sleep gives back its caches.

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_foundation::{NSDate, NSSet, NSUUID};
use objc2_web_kit::{
    WKWebsiteDataStore, WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeFetchCache, WKWebsiteDataTypeMemoryCache,
    WKWebsiteDataTypeOfflineWebApplicationCache,
};
use std::path::Path;

/// The profile was the visible one and is now hidden.
pub fn hidden(view: &wry::WebView) {
    // Nothing to do if it fails: the page just keeps its media going.
    let _ = view.evaluate_script(&crate::quiet_media(true));
}

/// The profile is now the visible one.
pub fn shown(view: &wry::WebView) {
    let _ = view.evaluate_script(&crate::quiet_media(false));
}

/// The profile in `dir` was just put to sleep (its webview is gone). Remove its disk, memory,
/// fetch and offline-app caches so 200+ sleeping profiles do not fill the disk; cookies, local
/// storage, IndexedDB and logins stay. Called on the main thread; WebKit removes the data in the
/// background and nothing waits for it.
pub fn trim(dir: &Path) {
    // No store_id means no webview ever ran here, so there is nothing to trim, and
    // `store_id` would make one.
    if !dir.join("store_id").is_file() {
        return;
    }
    let Ok(id) = crate::store_id(dir) else { return };
    let mtm = MainThreadMarker::new().expect("quiet::trim runs on the main thread");
    // SAFETY: on the main thread, with the profile's random id (only an all-zero one, odds 2^-128,
    // would throw); wisp needs macOS 14, where `dataStoreForIdentifier` exists. The WebKit
    // string constants are immutable statics.
    let (store, types) = unsafe {
        let store = WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(id), mtm);
        let types = NSSet::from_slice(&[
            WKWebsiteDataTypeDiskCache,
            WKWebsiteDataTypeMemoryCache,
            WKWebsiteDataTypeFetchCache,
            WKWebsiteDataTypeOfflineWebApplicationCache,
        ]);
        (store, types)
    };
    // The block holds a reference to the store, so the store outlives the removal.
    let keep = store.clone();
    let done = RcBlock::new(move || {
        let _ = &keep;
    });
    // SAFETY: every argument is a live object; WebKit copies the set and retains the block until
    // it has run, on the main thread.
    unsafe { store.removeDataOfTypes_modifiedSince_completionHandler(&types, &NSDate::distantPast(), &done) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn trim_leaves_a_folder_without_a_store_alone() {
        let dir = std::env::temp_dir().join(format!("wisp-quiet-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        trim(&dir);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "no store_id was made");
        trim(&dir.join("missing"));
        assert!(!dir.join("missing").exists(), "no folder was made");
        fs::remove_dir(&dir).unwrap();
    }

    /// Runs the scripts in JavaScriptCore, the engine WebKit uses, through `osascript`.
    #[test]
    fn hiding_pauses_media_and_showing_resumes_only_what_wisp_paused() {
        let check = crate::selftest::fake_media_page();
        let out = Command::new("osascript").args(["-l", "JavaScript", "-e", &check]).output().expect("osascript runs");
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_eq!(stdout.trim(), "ok", "{stderr}");
    }
}
