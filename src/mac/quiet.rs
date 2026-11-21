//! Keeping background profiles cheap on macOS: hidden ones stop playing media, and a profile
//! that goes to sleep gives back its caches.

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_foundation::{NSDate, NSSet, NSUUID};
use objc2_web_kit::{
    WKWebsiteDataStore, WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeFetchCache, WKWebsiteDataTypeMemoryCache,
    WKWebsiteDataTypeOfflineWebApplicationCache,
};
use std::path::Path;

/// Runs in the page with `true` when the profile is hidden and `false` when it is shown again,
/// so a hidden profile spends no CPU decoding media nobody sees or hears.
///
/// Hiding pauses every playing `video` and `audio` and marks it `data-wisp-paused`. While hidden,
/// a capture-phase `play` listener pauses whatever the page starts, and marks it too; synthetic
/// `play` events are ignored. Showing resumes only marked media, so what the user paused stays
/// paused. Media fed by a call (`srcObject` is a stream) keeps playing: the call runs either
/// way, so pausing it saves little and would cut the user off.
///
/// ponytail: cross-origin iframes, shadow roots and media never put in the page (`new Audio()`)
/// are out of reach, and iframes added or pages loaded while hidden get no listener.
const QUIET: &str = r#"(hide => {
  const live = m => !!m.srcObject && 'getTracks' in m.srcObject;
  const pause = m => { m.dataset.wispPaused = ''; m.pause(); };
  const each = d => {
    const w = d.defaultView;
    if (!w) return;
    if (!('__wispHidden' in w)) {
      w.addEventListener('play', e => {
        if (w.__wispHidden && e.isTrusted && !live(e.target)) pause(e.target);
      }, true);
    }
    w.__wispHidden = hide;
    if (hide) {
      for (const m of d.querySelectorAll('video, audio')) if (!m.paused && !live(m)) pause(m);
    } else {
      for (const m of d.querySelectorAll('[data-wisp-paused]')) {
        delete m.dataset.wispPaused;
        if (m.paused) m.play()?.catch(() => {});
      }
    }
    for (const f of d.querySelectorAll('iframe, frame')) if (f.contentDocument) each(f.contentDocument);
  };
  each(document);
})"#;

fn script(hide: bool) -> String {
    format!("{QUIET}({hide})")
}

/// The profile was the visible one and is now hidden.
pub fn hidden(view: &wry::WebView) {
    // Nothing to do if it fails: the page just keeps its media going.
    let _ = view.evaluate_script(&script(true));
}

/// The profile is now the visible one.
pub fn shown(view: &wry::WebView) {
    let _ = view.evaluate_script(&script(false));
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

    /// A page with a playing video, a paused audio, a call's video and a same-origin iframe with
    /// a playing audio. `HIDDEN` and `SHOWN` are replaced by the scripts wisp runs.
    const FAKE_PAGE: &str = r#"(() => {
  const fail = msg => { throw new Error(msg) };
  const media = (localName, paused, srcObject = null) => ({
    localName, paused, srcObject, dataset: {},
    pause() { this.paused = true },
    play() { this.paused = false; return Promise.resolve() },
  });
  const page = (items, frames) => ({
    defaultView: { listeners: [], addEventListener(type, fn, capture) { this.listeners.push({ type, fn, capture }) } },
    querySelectorAll: sel => ({
      'video, audio': items,
      '[data-wisp-paused]': items.filter(m => 'wispPaused' in m.dataset),
      'iframe, frame': frames,
    })[sel] ?? fail('unexpected selector ' + sel),
  });
  const video = media('video', false), audio = media('audio', true);
  const call = media('video', false, { getTracks: () => [] }), inner = media('audio', false);
  const items = [video, audio, call];
  const document = page(items, [{ contentDocument: page([inner], []) }, { contentDocument: null }]);
  const listeners = document.defaultView.listeners;
  const play = (m, isTrusted = true) => { m.paused = false; listeners[0].fn({ type: 'play', target: m, isTrusted }) };

  HIDDEN;
  if (!video.paused || !inner.paused) fail('playing media is paused, in iframes too');
  if (call.paused) fail('a call keeps playing');
  if ('wispPaused' in audio.dataset) fail('media the page had paused is not marked');
  const [first] = listeners;
  if (listeners.length !== 1 || first.type !== 'play' || first.capture !== true) fail('one capture-phase play listener');
  const late = media('video', true), fake = media('audio', true);
  items.push(late, fake);
  play(late);
  if (!late.paused) fail('media started while hidden is paused');
  play(fake, false);
  if (fake.paused) fail('a synthetic play event is ignored');
  fake.paused = true;
  HIDDEN;
  if (listeners.length !== 1) fail('the listener is added once');

  SHOWN;
  if (video.paused || inner.paused || late.paused) fail('what wisp paused plays again');
  if (!audio.paused || !fake.paused) fail('what the page paused stays paused');
  if (items.some(m => 'wispPaused' in m.dataset)) fail('the marks are gone');
  const next = media('video', true);
  play(next);
  if (next.paused) fail('shown pages play freely');
  return 'ok';
})()"#;

    /// Runs the scripts in JavaScriptCore, the engine WebKit uses, through `osascript`.
    #[test]
    fn hiding_pauses_media_and_showing_resumes_only_what_wisp_paused() {
        let check = FAKE_PAGE.replace("HIDDEN", &script(true)).replace("SHOWN", &script(false));
        let out = Command::new("osascript").args(["-l", "JavaScript", "-e", &check]).output().expect("osascript runs");
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_eq!(stdout.trim(), "ok", "{stderr}");
    }
}
