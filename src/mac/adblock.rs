//! Ad and tracker blocking on macOS with WebKit's content rule lists.
//! STUB: phase 2 fills this in. Keep these two signatures.

use std::path::Path;

/// Compile `crate::rules::rules_json()` into a rule list stored under `store_dir`.
/// Called once on the main thread at start, before any profile opens.
pub fn init(_store_dir: &Path) {}

/// Add the compiled rule list to one profile's webview, if compilation has finished.
/// Called on the main thread right after each profile's webview is built.
pub fn apply(_view: &wry::WebView) {}
