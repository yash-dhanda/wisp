//! macOS-only parts. One file per feature; main.rs calls them by the names declared here.

pub mod adblock;
pub mod ask;
pub mod console;
pub mod downloads;
pub mod handoff;
pub mod mem;
pub mod menu;
pub mod proxy;
pub mod quiet;
pub mod page;
pub mod quit;
pub mod storage;
pub mod stores;
pub mod window;

/// Injected into every page of a `--bench` run: WebKit on macOS has no public mute switch, so
/// mute each media element the moment it starts playing.
pub const MUTE_MEDIA: &str = "document.addEventListener('play', e => { e.target.muted = true }, true);";
