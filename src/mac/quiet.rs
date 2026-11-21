//! Keeping background profiles cheap on macOS: hidden ones stop playing media, and a profile
//! that goes to sleep gives back its disk cache.
//! STUB: the quiet task fills this in. Keep these signatures.

use std::path::Path;

/// The profile was the visible one and is now hidden.
pub fn hidden(_view: &wry::WebView) {}

/// The profile is now the visible one.
pub fn shown(_view: &wry::WebView) {}

/// The profile in `dir` was just put to sleep (its webview is gone). Remove its disk cache;
/// cookies, local storage and logins stay.
pub fn trim(_dir: &Path) {}
