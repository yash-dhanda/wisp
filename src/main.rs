#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! wisp: a small multi-profile browser shell. The system webview does the rendering;
//! this file owns the window, the profile list and the RAM benchmark.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Window, WindowBuilder},
};
#[cfg(not(target_os = "macos"))]
use tao::window::{Icon, Theme};
use wry::{
    PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder,
    dpi::{LogicalPosition, LogicalSize as WrySize},
};

const SIDEBAR: u32 = 264;
const HOME: &str = "https://duckduckgo.com";
/// How many profiles stay loaded at once unless the user changes it in the sidebar.
const DEFAULT_MAX_LIVE: usize = 30;

type Res<T = ()> = Result<T, Box<dyn std::error::Error>>;

mod rules;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac::{adblock, mem, quiet, stores};
#[cfg(windows)]
mod win;
#[cfg(windows)]
use win::{adblock, mem, quiet};
/// Only macOS keeps a profile's site data outside its folder (see `mac/stores.rs`).
#[cfg(not(target_os = "macos"))]
mod stores {
    pub fn track() {}
    pub fn catch_stop() {}
    pub fn stop_asked() -> bool {
        false
    }
    pub struct Removal;
    impl Removal {
        pub fn new() -> Self {
            Self
        }
        pub fn done(&mut self) -> bool {
            true
        }
    }
}
#[cfg(any(windows, test))]
mod winproxy;
#[cfg(any(windows, target_os = "macos", test))]
mod dns;
mod network;
mod json;
mod library;
mod bundle;
mod update;
mod userscripts;
mod scripthub;
mod sharing;
mod http;
mod share;
mod account;
mod vault;
mod record;
mod sync;
mod syncing;
#[cfg(any(windows, target_os = "macos", test))]
mod relay;
mod traffic;
mod fingerprint;
mod identity;
mod press;
mod pool;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod selftest;
#[cfg(any(windows, target_os = "macos"))]
mod apptest;
#[cfg(any(windows, target_os = "macos"))]
mod relay_test;

/// Lite mode per profile: a second rule list on Linux and macOS, a per-request check on Windows.
#[cfg(target_os = "linux")]
use adblock::set_lite;
#[cfg(target_os = "macos")]
use mac::adblock::set_lite;
#[cfg(windows)]
use win::adblock::set_lite;

/// Hidden profiles stop playing media (see `quiet_media`); one put to sleep gives back its disk
/// cache, so hundreds of sleeping profiles do not fill the disk. Cookies, storage and logins
/// stay. macOS and Windows have their own (`mac::quiet`, `win::quiet`).
#[cfg(target_os = "linux")]
mod quiet {
    pub fn hidden(view: &wry::WebView) {
        let _ = view.evaluate_script(&crate::quiet_media(true));
    }

    pub fn shown(view: &wry::WebView) {
        let _ = view.evaluate_script(&crate::quiet_media(false));
    }

    /// WebKitGTK keeps the HTTP cache in `WebKitCache` inside the profile's folder.
    pub fn trim(dir: &std::path::Path) {
        let _ = std::fs::remove_dir_all(dir.join("WebKitCache"));
    }
}

/// Logical px between the top of the window and the page view. On macOS the transparent title
/// bar sits over the top of the window; the sidebar runs under it, the page may not.
#[cfg(target_os = "macos")]
const CONTENT_TOP: u32 = mac::window::TITLEBAR;
#[cfg(not(target_os = "macos"))]
const CONTENT_TOP: u32 = 0;

/// Runs in every page on Linux and Windows: the browser shortcuts, since a bare web view has
/// none. Ctrl+K asks for the sidebar's profile switcher, Ctrl+1..9 for the awake profile in that
/// place (the way browsers pick a tab), Ctrl+L for the address box, Ctrl+F for find in page;
/// Ctrl+R reloads, Alt+Left/Right or Ctrl+[ / ] go back and forward, Ctrl with + - 0 zooms.
/// It listens last and stands down if the site already used the key (Slack, Discord and GitHub
/// have their own Ctrl+K).
///
/// macOS gets these as Cmd shortcuts in the menu bar instead (see `mac::menu`): wry keeps Cmd+key
/// from ever reaching a page there, and Control+key is text editing (Control+K deletes to the
/// end of the line, Control+F moves the caret), which a page listener would break.
#[cfg(not(target_os = "macos"))]
const PAGE_KEYS: &str = r#"
window.addEventListener('keydown', e => {
  if (e.defaultPrevented) return;
  const k = e.key.toLowerCase(), mod = e.metaKey || e.ctrlKey;
  let say = '';
  if (mod && !e.altKey && (k === '=' || k === '+')) say = 'zoomin'; // + needs Shift on most layouts
  else if (e.shiftKey) return;
  else if (mod && !e.altKey) {
    if (k === 'k') say = 'switcher';
    else if (k === '-') say = 'zoomout';
    else if (k === '0') say = 'zoom0';
    else if (k === 'l') say = 'address';
    else if (k === 'f') say = 'find';
    else if (/^[1-9]$/.test(k)) say = 'nth' + k;
    else if (k === 'r') location.reload();
    else if (k === '[') history.back();
    else if (k === ']') history.forward();
    else return;
  } else if (e.altKey && !mod && k === 'arrowleft') history.back();
  else if (e.altKey && !mod && k === 'arrowright') history.forward();
  else return;
  if (say) window.ipc.postMessage(say);
  e.preventDefault();
});
"#;

/// Pull to refresh (see pull.js). Windows and Linux: macOS has its own scroll feel and menu.
#[cfg(not(target_os = "macos"))]
const PAGE_PULL: &str = include_str!("pull.js");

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
const QUIET_MEDIA: &str = r#"(hide => {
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

/// The script hiding (`true`) or showing (`false`) a profile runs in its page.
fn quiet_media(hide: bool) -> String {
    format!("{QUIET_MEDIA}({hide})")
}

/// Runs in every page and frame. A profile is one page, so a link, form or script that wants a new window
/// gets this one instead. One that names a frame of the page keeps it. A frame of another site can take the
/// page along only as the engine lets it: after a click.
// Not wry's handler for new windows: on macOS that panics for a window that is on no screen.
// ponytail: sign-in popups that talk back to the page that opened them (some "Sign in with ..."
// buttons) need a real second view.
const PAGE_WINDOWS: &str = r#"(() => {
  const open = window.open, submit = HTMLFormElement.prototype.submit, click = HTMLElement.prototype.click;
  const named = (w, name) => {
    try {
      if (w.name === name || [...w.document.querySelectorAll('iframe[name],frame[name]')].some(f => f.getAttribute('name') === name)) return true;
    } catch (e) {} // another site's
    for (let i = 0; i < w.length; i++) if (named(w[i], name)) return true;
    return false;
  };
  const another = name => !!name && !/^_(self|top|parent)$/i.test(name) && (/^_blank$/i.test(name) || !named(top, name));
  const base = () => { const b = document.querySelector('base[target]'); return b && b.getAttribute('target'); };
  const link = a => { if (another(a.getAttribute('target') || base())) a.setAttribute('target', '_top'); };
  const form = (f, by) => {
    const own = by && by.getAttribute('formtarget');
    if (another(own || f.getAttribute('target') || base())) (own ? by : f).setAttribute(own ? 'formtarget' : 'target', '_top');
  };
  document.addEventListener('click', e => {
    const a = e.composedPath().find(n => n.nodeType === 1 && /^(a|area)$/i.test(n.localName));
    if (a) link(a);
  }, true);
  document.addEventListener('submit', e => form(e.target, e.submitter), true);
  HTMLFormElement.prototype.submit = function () { form(this); return submit.call(this); };
  // A link that is not on the page: its click is heard nowhere.
  HTMLElement.prototype.click = function () { if (this instanceof HTMLAnchorElement && !this.isConnected) link(this); return click.call(this); };
  window.open = function (url, name) {
    if (name && !another(String(name))) return open.apply(window, arguments);
    if (url) { if (window === top) location.assign(url); else open.call(window, url, '_top'); }
    return null;
  };
})();
"#;

enum Msg {
    /// Command from the sidebar page.
    Ui(String),
    /// The page of this profile said one of `PAGE_KEYS`' words: (profile, word).
    Page(String, String),
    /// A wisp shortcut picked in the macOS menu bar: its word (see `mac::menu`).
    #[cfg(target_os = "macos")]
    Menu(&'static str),
    /// Quit from the Dock, or a log out, which wisp answers once the last changes are sent.
    #[cfg(target_os = "macos")]
    Quit,
    /// The first page of a waking profile has arrived: (profile, address).
    Arrived(String, String),
    /// (macOS) A page has come to this profile and takes the place of the one before.
    There(String),
    /// A profile finished loading a page.
    Loaded(String),
    /// A profile's page got another title: (profile, title).
    Titled(String, String),
    /// A profile's download, on macOS: (profile, how it stands).
    #[cfg(target_os = "macos")]
    Download(String, mac::downloads::News),
    /// What a profile read for wisp, on macOS and Windows: (profile, number of the question, type and bytes or why not).
    #[cfg(any(windows, target_os = "macos"))]
    File(String, usize, Result<(String, Vec<u8>), String>),
    /// A profile's web process ended on its own: (profile, engine's reason).
    Died(String, String),
    /// A proxy test finished in the background: (the sidebar's id for it, milliseconds or why not).
    NetTest(String, Result<u32, String>),
    /// A profile met a link to a `.user.js`: (profile, address). See `scripthub`.
    Install(String, String),
    /// A profile's page answered a question about a script being read: (profile, which, answer).
    Read(String, scripthub::Read, String),
    /// The background check found a newer wisp: its version.
    Update(String),
    /// A page linked to a shared profile: the address (see `sharing`).
    Offer(String, String, network::Proxy),
    /// The webview that moves site data is on a page, or its page answered: (which job, address or answer).
    PorterAt(u64, String),
    PorterSaid(u64, String),
    /// WebKit named the sites that saved something in that webview's profile.
    #[cfg(target_os = "macos")]
    PorterSites(u64, Vec<String>),
    /// A background thread of `sharing` is done.
    Share(u64, sharing::Answer),
    /// Something a thread of `syncing` needs done here, of which turn it is.
    Account(u64, syncing::Work),
    /// A DNS service the user chose was tried: its address, and why it cannot be used.
    #[cfg(any(windows, target_os = "macos"))]
    Dns(String, Result<(), String>),
    /// (macOS) Where the proxy of this profile comes out, or why that was not found.
    #[cfg(target_os = "macos")]
    Exit(String, network::Proxy, Result<identity::Exit, String>),
    /// A page of this profile asks the user something (see `mac::ask`).
    #[cfg(target_os = "macos")]
    Ask(String, mac::ask::Question),
}

/// The app icon at 64 px, raw RGBA (assets/icon-64.rgba, rendered from assets/wisp.svg). The exe
/// carries its own copy (assets/wisp.res) for Explorer; this one is the window's and taskbar's.
#[cfg(not(target_os = "macos"))]
fn window_icon() -> Option<Icon> {
    Icon::from_rgba(include_bytes!("../assets/icon-64.rgba").to_vec(), 64, 64).ok()
}

/// The window's own background, under the page area while no page is drawn there: the sidebar's
/// ground colour for the theme (see ui.html), so it is never a white void in dark mode.
#[cfg(not(target_os = "macos"))]
fn paint_ground(window: &Window, theme: Theme) {
    let ground = if theme == Theme::Dark { (32, 32, 32, 255) } else { (243, 243, 243, 255) };
    window.set_background_color(Some(ground));
}

/// Whether a profile that woke at `first` and was sent to `next` before any page came is now, at
/// `url`, still where it woke. Not when the site of `next` took it to another address of its own.
fn woke_elsewhere(url: &str, first: &str, next: &str) -> bool {
    let site = |u: &str| share::origin_of(u).and_then(|o| Some(o.split_once("://")?.1.trim_start_matches("www.").to_string()));
    url != next && (url == first || site(url) != site(next) && site(url) == site(first))
}

/// Profile names double as folder names, so this is the path-traversal guard.
fn valid_name(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Whether `profile` is in the middle of a download, which sleep would cut off. Known on macOS only.
fn downloading(profile: &str) -> bool {
    #[cfg(target_os = "macos")]
    return mac::downloads::busy(profile);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = profile;
        false
    }
}

/// Windows keeps some names for devices ("nul"; before Windows 11 also "con", "aux" and others): no folder has one.
/// Elsewhere nothing is.
fn device_path(path: &Path) -> bool {
    cfg!(windows) && std::path::absolute(path).is_ok_and(|p| p.as_os_str().as_encoded_bytes().starts_with(br"\\.\"))
}

const DEVICE_NAME: &str = "Windows keeps that name for itself. Pick another name.";

/// Windows: unpacked browser extensions, a folder each, in this folder of the profiles' folder (not a profile: the dot).
#[cfg(windows)]
const EXTENSIONS: &str = ".extensions";

fn data_root() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    #[cfg(target_os = "macos")]
    let base = home.join("Library/Application Support");
    #[cfg(not(target_os = "macos"))]
    let base = ["LOCALAPPDATA", "XDG_DATA_HOME"]
        .iter()
        .find_map(|k| std::env::var_os(k).map(PathBuf::from))
        .unwrap_or_else(|| home.join(".local/share"));
    base.join("wisp").join("profiles")
}

/// Linux: WebKitGTK keeps a profile's site data in the profile's folder, as the `cookies` file and
/// folders; all that wisp keeps there are other files. So that logins which replace it do not mix with it.
#[cfg(any(target_os = "linux", test))]
fn drop_site_data(dir: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else if entry.file_name() == "cookies" {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Whether `path` lies at least `depth` levels inside `dir`, with no `..` that could climb back
/// out. Guards removals of folders whose path came from a file (Windows site data, see
/// `win::forget`).
#[cfg(any(windows, test))]
fn inside_at_depth(dir: &Path, path: &Path, depth: usize) -> bool {
    !path.components().any(|c| matches!(c, std::path::Component::ParentDir))
        && path.strip_prefix(dir).is_ok_and(|rest| rest.components().count() >= depth.max(1))
}

/// A profile's site-data id on macOS (data store) and Windows (WebView2 profile name): 16 random
/// bytes made once and kept in its folder, so a renamed profile keeps its logins.
#[cfg(any(target_os = "macos", windows, test))]
fn store_id(dir: &Path) -> std::io::Result<[u8; 16]> {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let file = dir.join("store_id");
    // With another id the profile would be signed out everywhere, and be backed up like that.
    if let Some(id) = network::read_kept(&file)?.and_then(|bytes| <[u8; 16]>::try_from(bytes).ok()) {
        return Ok(id);
    }
    // Each RandomState carries fresh random keys: unique ids without a dependency. Not a secret.
    let random = || RandomState::new().build_hasher().finish().to_ne_bytes();
    let mut id = [0u8; 16];
    id[..8].copy_from_slice(&random());
    id[8..].copy_from_slice(&random());
    network::write_atomic(&file, &id, false)?;
    #[cfg(target_os = "macos")]
    stores::made(&id);
    Ok(id)
}

/// Whether the sidebar may show `url`: only its own page, which comes `first`. What is in the sidebar can
/// tell wisp to do anything, and a link or file dropped on it would be opened there (WebView2 does that).
fn own_page(url: &str, first: bool) -> bool {
    url == "about:blank" || first && !["http:", "https:", "file:", "blob:", "ftp:"].iter().any(|from| url.to_ascii_lowercase().starts_with(from))
}

/// The window plus whatever the platform needs to host several webviews in it.
/// Windows: the name of the profile's WebView2 profile, which stays when wisp's is renamed.
#[cfg(windows)]
fn webview2_name(dir: &Path) -> std::io::Result<String> {
    Ok(store_id(dir)?.iter().map(|b| format!("{b:02x}")).collect())
}

struct Host {
    window: Window,
    /// GTK lays the webviews out itself: sidebar fixed width, the visible profile takes the rest.
    #[cfg(target_os = "linux")]
    hbox: gtk::Box,
}

impl Host {
    fn new(window: Window) -> Self {
        #[cfg(target_os = "linux")]
        let hbox = {
            use gtk::prelude::*;
            use tao::platform::unix::WindowExtUnix;
            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            window.default_vbox().expect("tao default vbox").pack_start(&hbox, true, true, 0);
            hbox.show_all();
            hbox
        };
        Self {
            window,
            #[cfg(target_os = "linux")]
            hbox,
        }
    }

    fn attach<'a>(&'a self, builder: WebViewBuilder<'a>) -> wry::Result<WebView> {
        #[cfg(target_os = "linux")]
        {
            use wry::WebViewBuilderExtUnix;
            builder.build_gtk(&self.hbox)
        }
        #[cfg(not(target_os = "linux"))]
        builder.build_as_child(&self.window)
    }

    /// (sidebar, content) rectangles. Only Windows/macOS use them; GTK ignores bounds in a Box.
    /// `wide`: no profile is on screen, so the sidebar takes the whole window as a profile picker.
    fn rects(&self, wide: bool) -> (Rect, Rect) {
        let size = self.window.inner_size().to_logical::<u32>(self.window.scale_factor());
        let rect = |x: u32, y: u32, w: u32| Rect {
            position: LogicalPosition::new(x, y).into(),
            size: WrySize::new(w, size.height.saturating_sub(y)).into(),
        };
        let side = if wide { size.width } else { SIDEBAR };
        (rect(0, 0, side), rect(SIDEBAR, CONTENT_TOP, size.width.saturating_sub(SIDEBAR)))
    }
}

struct Profile {
    view: WebView, // declared first so it drops before its context
    #[cfg(target_os = "macos")]
    pane: Option<mac::console::Pane>,
    _ctx: WebContext,
    /// Value of `App::tick` when this profile was last shown; lowest = first to be put to sleep.
    used: u64,
    /// When it woke, until its first page finishes loading. Older than `App::LOAD_TIMEOUT`
    /// counts as finished, so a page that never reports does not hold up the wake queue.
    loading: Option<Instant>,
    /// The address it woke at, until its first page arrives, and one the user entered before that.
    /// WebView2 may drop the second of two addresses given that quickly (see `App::arrived`).
    first: Option<String>,
    next: Option<String>,
    /// (macOS) The address wisp or the user asked for, until a page comes: it is shown meanwhile (see `address`).
    asked: Option<String>,
    /// Where the script button was clicked last, and whether the script runs there since (see `press`).
    pressed: Option<(String, bool)>,
    /// It runs in the page that is there.
    pressing: bool,
    /// Page zoom, 1.0 = 100%. Kept in the profile's `zoom` file so it survives sleep.
    zoom: f64,
    /// The last title heard of, with the address it was for.
    title: (String, String),
}

impl Profile {
    /// The address of the page that is there.
    fn page(&self) -> Option<String> {
        #[cfg(target_os = "macos")]
        return mac::page::there(&self.view);
        #[cfg(not(target_os = "macos"))]
        self.view.url().ok()
    }

    /// Run `js` in the page. On macOS out of the page's sight, in a world of its own.
    fn run_apart(&self, js: &str) {
        #[cfg(target_os = "macos")]
        mac::page::run_apart(&self.view, js);
        #[cfg(not(target_os = "macos"))]
        let _ = self.view.evaluate_script(js);
    }

    /// The same, or that of the page on its way if the user asked for it and not the page itself.
    fn address(&self) -> Option<String> {
        self.view.url().ok().filter(|now| self.asked.as_ref() == Some(now)).or_else(|| self.page())
    }
}

/// Data stores of deleted profiles still to remove (macOS): id -> (tries this run, last try).
#[cfg(target_os = "macos")]
type Forget = BTreeMap<[u8; 16], (u32, Option<Instant>)>;

struct App {
    host: Host,
    proxy: EventLoopProxy<Msg>,
    root: PathBuf,
    ui: WebView,
    live: BTreeMap<String, Profile>,
    active: Option<String>,
    /// Cap on awake profiles, 0 for none. Past it the pool puts the least recently shown one to
    /// sleep (data kept).
    max_live: usize,
    /// Free RAM to keep, in MB, 0 for none. Under it the pool puts profiles to sleep.
    floor_mb: u64,
    /// The user quit from the Dock: AppKit waits to be told that wisp may end.
    #[cfg(target_os = "macos")]
    by_dock: bool,
    /// The self-test sends commands with no event loop to move a profile's logins in, so there a
    /// new proxy is put on the store the profile has. `--apptest proxy-change` checks the move.
    #[cfg(target_os = "macos")]
    keeps_store: bool,
    /// Profiles with a `pinned` / `lite` marker file in their folder. Read from disk once at
    /// start and changed together with the markers, so `sync` and `evict` touch no files.
    pinned: BTreeSet<String>,
    lite: BTreeSet<String>,
    /// Profiles that have a proxy, with its settings (never the password), read from their
    /// `network` files once at start and kept in step with them, so `sync` touches no files.
    net: BTreeMap<String, network::Proxy>,
    /// The profile whose network the sidebar asked about last (`netget`): what a test whose
    /// password is `network::KEEP` means.
    net_edit: Option<String>,
    /// Userscripts, pull to refresh and the update notice (see scripthub.rs).
    press: press::Press,
    hub: scripthub::Hub,
    /// Sending a profile to someone and taking one in (see sharing.rs).
    sharing: sharing::Sharing,
    /// The account everything here belongs to (see syncing.rs).
    account: syncing::Syncing,
    /// Windows: what every profile with a proxy connects through. macOS: those without one, when a DNS
    /// service was chosen. Started with the first one.
    #[cfg(any(windows, target_os = "macos"))]
    relay: Option<relay::Relay>,
    /// Windows: the DNS service the user chose, for profiles without a proxy ("": Windows' own). The one
    /// the browser was started with, which only a new start of wisp changes. Whether one is being tried.
    /// (macOS the same: WebKit keeps to the way out a data store first had.)
    #[cfg(any(windows, target_os = "macos"))]
    dns: (String, String, bool),
    /// (macOS) The resolver for `dns`, made with the relay.
    #[cfg(target_os = "macos")]
    doh: Option<Arc<dns::Doh>>,
    /// (macOS) "Count data for every profile": the choice, and what it was when wisp started, which is
    /// what is in effect: WebKit keeps to the way out a data store first had.
    count_all: (bool, bool),
    /// (macOS) The data stores that went through the relay this run.
    #[cfg(target_os = "macos")]
    relayed: BTreeSet<String>,
    /// What each profile's pages moved (traffic.rs), and the totals kept on disk.
    traffic: Arc<traffic::Traffic>,
    ledger: traffic::Ledger,
    /// The profile whose Data panel is open, and when the numbers are next saved and shown.
    data_open: Option<String>,
    data_at: Instant,
    /// Asleep profiles waiting to wake in the background, next first (see `pump`).
    queue: VecDeque<String>,
    /// Free RAM, wisp's own RAM and RAM per awake profile, in KiB; 0 means unknown. Measuring
    /// scans every process, so `measure` runs every `MEASURE_EVERY` and after each page load,
    /// and `estimate` keeps the numbers roughly right in between.
    free_kb: u64,
    /// The system said memory is short at the last measurement, and when a profile was last put
    /// to sleep for that.
    pressure: bool,
    eased_at: Option<Instant>,
    /// When the user was told that closing wisp would cut a download off.
    #[cfg(target_os = "macos")]
    warned: Option<Instant>,
    wisp_kb: u64,
    avg_kb: u64,
    measured_at: Instant,
    /// macOS: where downloads go, and the last one that was saved, for "Show".
    #[cfg(target_os = "macos")]
    downloads: PathBuf,
    #[cfg(target_os = "macos")]
    saved: Option<PathBuf>,
    /// macOS keeps a profile's site data in a WebKit data store outside its folder, and WebKit
    /// will not remove a store that a just-closed webview still holds. Deleted profiles' store
    /// ids wait here, and in `<root>/.forget` in case wisp quits first, until the store is
    /// gone. See `forget_stores`.
    #[cfg(target_os = "macos")]
    forget: Arc<Mutex<Forget>>,
    tick: u64,
    /// RAM bench run: media may autoplay (worst-case load) and every page is muted.
    bench: bool,
    /// The profile shown before the current one: the switcher offers it first.
    previous: Option<String>,
    /// Whether the sidebar has the whole window (no profile on screen; see `layout`), and the
    /// window title last set. Both change only through `sync`, which takes `&self`.
    wide: Cell<bool>,
    title: RefCell<String>,
    /// Names just renamed away or deleted, each with the time it stops being watched. WebKitGTK's
    /// network process outlives the webview by a moment and writes a `storage` folder back at
    /// the old path, which would show up as a profile nobody made. See `sweep_ghosts`.
    ghosts: Vec<(String, Instant)>,
    /// Profiles just put to sleep, each with the time it stops being watched. WebKitGTK's network
    /// process can write the disk cache back after `quiet::trim` removed it, so `sweep_ghosts`
    /// trims again while the profile is still asleep. Cookies and storage are never touched.
    #[cfg(target_os = "linux")]
    trims: Vec<(String, Instant)>,
}

impl App {
    /// How long a renamed or deleted name is watched for WebKit writing its folder back.
    const GHOST_WINDOW: Duration = Duration::from_secs(30);
    /// Free RAM the pool keeps until the user picks another floor.
    const DEFAULT_FLOOR_MB: u64 = 2048;
    /// How often RAM is measured when nothing else happens.
    const MEASURE_EVERY: Duration = Duration::from_secs(10);
    /// After a profile is put to sleep under memory pressure, how long before another is, unless
    /// the user wakes one. Shorter than `MEASURE_EVERY`, so each measurement may act.
    const EASE_AFTER: Duration = Duration::from_secs(5);
    /// A page still loading after this stops counting as loading.
    const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
    /// Marker files in a profile's folder.
    const PINNED: &str = "pinned";
    const LITE: &str = "lite";
    /// In the profiles folder: the DNS service. Android's name for it too.
    #[cfg(any(windows, target_os = "macos"))]
    const DNS: &str = ".dns";
    /// In a profile's folder: the sites it shows with their ads, one per line. Android's name for it too.
    #[cfg(any(windows, target_os = "macos"))]
    const ADS_ON: &str = "ads_on";
    /// In the profiles folder: every profile's data is counted. Android's name for it too.
    const COUNT_ALL: &str = ".count_all";
    const DATA_EVERY: Duration = Duration::from_secs(5);

    fn new(host: Host, proxy: EventLoopProxy<Msg>, root: PathBuf) -> Res<Self> {
        fs::create_dir_all(&root)?;
        #[cfg(windows)]
        win::forget_pending(&root); // before any webview holds the shared folder
        #[cfg(windows)]
        let dns = {
            let chosen = fs::read_to_string(root.join(Self::DNS)).ok().and_then(|text| dns::clean(&text));
            let there = win::set_dns(&root.join(win::SHARED), chosen.as_deref(), Duration::from_secs(10));
            let chosen = chosen.unwrap_or_default();
            (chosen.clone(), if there { chosen } else { "?".to_string() }, false)
        };
        #[cfg(target_os = "macos")]
        let dns = {
            let chosen = fs::read_to_string(root.join(Self::DNS)).ok().and_then(|text| dns::clean(&text)).unwrap_or_default();
            (chosen.clone(), chosen, false)
        };
        let count_all = cfg!(target_os = "macos") && root.join(Self::COUNT_ALL).is_file();
        let count_all = (count_all, count_all);
        let traffic = traffic::Traffic::new();
        let ledger = traffic::Ledger::open(&root, traffic.clone());
        adblock::init(&root.join(".filters"));
        // Tests and benches have a folder of their own, and what they download stays in it.
        #[cfg(target_os = "macos")]
        let downloads = if root == data_root() { PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Downloads") } else { root.join(".downloads") };
        let max_live = Self::setting(&root, ".max_live").unwrap_or(DEFAULT_MAX_LIVE);
        let floor_mb = Self::setting(&root, ".floor_mb").unwrap_or(Self::DEFAULT_FLOOR_MB);
        let ipc = proxy.clone();
        let html = include_str!("ui.html");
        // Lets the sidebar's stylesheet leave room for the traffic lights.
        #[cfg(target_os = "macos")]
        let html = html.replacen(r#"<html lang="en">"#, r#"<html lang="en" data-os="mac">"#, 1);
        // Windows: a data folder of wisp's own (see `win::SIDEBAR`), kept for the app's life.
        #[cfg(windows)]
        let sidebar = Box::leak(Box::new(WebContext::new(Some(root.join(win::SIDEBAR)))));
        #[cfg(windows)]
        let builder = {
            use wry::WebViewBuilderExtWindows;
            WebViewBuilder::new_with_web_context(sidebar).with_additional_browser_args(crate::winproxy::base_args())
        };
        #[cfg(not(windows))]
        let builder = WebViewBuilder::new();
        let first = std::cell::Cell::new(true);
        let ui = host.attach(
            builder
                .with_html(html)
                .with_navigation_handler(move |url| own_page(&url, first.replace(false)))
                .with_bounds(host.rects(true).0)
                .with_devtools(false) // for pages only, and a debug build has it on by itself
                .with_ipc_handler(move |req| drop(ipc.send_event(Msg::Ui(req.into_body())))),
        )?;
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            use wry::WebViewExtUnix;
            // Starts wide, as the profile picker; `layout` narrows it once a profile shows.
            host.hbox.set_child_packing(&ui.webview(), true, true, 0, gtk::PackType::Start);
        }
        #[cfg(target_os = "macos")]
        let forget = {
            let ids = fs::read(root.join(".forget")).unwrap_or_default();
            Arc::new(Mutex::new(ids.as_chunks::<16>().0.iter().map(|&id| (id, (0, None))).collect()))
        };
        let hub = scripthub::Hub::new(&root);
        let press = press::Press::load(&root);
        let account = syncing::Syncing::new(&root);
        let mut app = Self {
            host,
            proxy,
            root,
            ui,
            live: BTreeMap::new(),
            active: None,
            max_live,
            floor_mb,
            #[cfg(target_os = "macos")]
            downloads,
            #[cfg(target_os = "macos")]
            saved: None,
            #[cfg(target_os = "macos")]
            by_dock: false,
            #[cfg(target_os = "macos")]
            keeps_store: false,
            pinned: BTreeSet::new(),
            lite: BTreeSet::new(),
            net: BTreeMap::new(),
            net_edit: None,
            press,
            hub,
            sharing: Default::default(),
            account,
            #[cfg(any(windows, target_os = "macos"))]
            relay: None,
            #[cfg(any(windows, target_os = "macos"))]
            dns,
            #[cfg(target_os = "macos")]
            doh: None,
            count_all,
            #[cfg(target_os = "macos")]
            relayed: Default::default(),
            ledger,
            traffic,
            data_open: None,
            data_at: Instant::now() + Self::DATA_EVERY,
            queue: VecDeque::new(),
            free_kb: 0,
            pressure: false,
            eased_at: None,
            #[cfg(target_os = "macos")]
            warned: None,
            wisp_kb: 0,
            avg_kb: 0,
            measured_at: Instant::now(),
            #[cfg(target_os = "macos")]
            forget,
            tick: 0,
            bench: false,
            previous: None,
            wide: Cell::new(true),
            title: RefCell::new(String::new()),
            ghosts: Vec::new(),
            #[cfg(target_os = "linux")]
            trims: Vec::new(),
        };
        for name in app.names() {
            let dir = app.root.join(&name);
            #[cfg(target_os = "macos")]
            if let Some(id) = fs::read(dir.join("store_id")).ok().and_then(|id| <[u8; 16]>::try_from(id).ok()) {
                app.ledger.track(&name, &traffic::id_hex(&id), &dir);
            }
            if dir.join(Self::PINNED).exists() {
                app.pinned.insert(name.clone());
            }
            if dir.join(Self::LITE).exists() {
                app.lite.insert(name.clone());
            }
            app.remember_net(&name);
            #[cfg(target_os = "macos")]
            app.drop_next_store(&name);
        }
        app.account_start();
        Ok(app)
    }

    /// A number kept in a file under the profile root, if the file holds one.
    fn setting<T: std::str::FromStr>(root: &Path, file: &str) -> Option<T> {
        fs::read_to_string(root.join(file)).ok()?.trim().parse().ok()
    }

    /// Move the keyboard to the sidebar's find box, with the previous profile picked, so
    /// "shortcut, Enter" flips between two profiles and "shortcut, a few letters, Enter" reaches
    /// any other. Only the visible profile's page may ask.
    fn switcher(&self, asker: &str) {
        if self.active.as_deref() == Some(asker) {
            let _ = self.ui.focus();
            let _ = self.ui.evaluate_script("focusFind(true)");
        }
    }

    /// Move the keyboard to the sidebar's address box. Only the visible profile's page may ask.
    fn address(&self, asker: &str) {
        if self.active.as_deref() == Some(asker) {
            let _ = self.ui.focus();
            let _ = self.ui.evaluate_script("document.getElementById('url').focus()");
        }
    }

    const ZOOM_MIN: f64 = 0.5;
    const ZOOM_MAX: f64 = 3.0;

    /// Zoom the visible profile's page one 10% step in (1) or out (-1), or back to 100% (0).
    fn zoom(&mut self, asker: &str, step: i32) -> Res {
        let file = self.root.join(asker).join("zoom");
        let Some(p) = self.live.get_mut(asker).filter(|_| self.active.as_deref() == Some(asker)) else { return Ok(()) };
        let tenths = if step == 0 { 10.0 } else { (p.zoom * 10.0).round() + f64::from(step) };
        p.zoom = (tenths / 10.0).clamp(Self::ZOOM_MIN, Self::ZOOM_MAX);
        p.view.zoom(p.zoom)?;
        let _ = network::write_atomic(&file, format!("{:.1}", p.zoom).as_bytes(), false);
        self.touch(asker, "s");
        Ok(())
    }

    /// Act on a word from a page (see `PAGE_KEYS`). Pages are untrusted: anything but these
    /// words is ignored. Returns whether the sidebar needs redrawing.
    fn page_said(&mut self, asker: &str, word: &str) -> Res<bool> {
        match (word, word.strip_prefix("nth").and_then(|n| n.parse::<usize>().ok())) {
            ("switcher", _) => self.switcher(asker),
            ("address", _) => self.address(asker),
            ("find", _) if self.active.as_deref() == Some(asker) => {
                let _ = self.ui.focus();
                let _ = self.ui.evaluate_script("seek()");
            }
            ("zoomin", _) => self.zoom(asker, 1)?,
            ("zoomout", _) => self.zoom(asker, -1)?,
            ("zoom0", _) => self.zoom(asker, 0)?,
            (_, Some(place @ 1..=9)) => return self.nth(asker, place),
            _ => {}
        }
        Ok(false)
    }

    /// A shortcut from the macOS menu bar (see `mac::menu`). It acts on the visible profile
    /// wherever the keyboard is, sidebar included. Returns whether the sidebar needs redrawing.
    #[cfg(target_os = "macos")]
    fn menu(&mut self, word: &str) -> Res<bool> {
        if !self.may_use() {
            return Ok(false);
        }
        if word == "switcher" {
            let _ = self.ui.focus();
            let _ = self.ui.evaluate_script("focusFind(true)");
            return Ok(false);
        }
        if word == "bookmarks" {
            let _ = self.ui.focus();
            let _ = self.ui.evaluate_script("marksOpen()");
            return Ok(false);
        }
        let Some(active) = self.active.clone() else { return Ok(false) };
        match word {
            "bookmark" => self.on_ui("star").map(|()| true),
            "reload" | "back" | "fwd" => self.on_ui(word).map(|()| false),
            "press" => self.on_ui("press").map(|()| true),
            "console" => self.on_ui("console").map(|()| false),
            "copylink" | "print" => self.on_ui(word).map(|()| false),
            _ => self.page_said(&active, word),
        }
    }

    /// Show the awake profile in `place` (from 1) of the sidebar's Awake list, which is in name
    /// order like `live`. Only the visible profile's page may ask. Returns whether it switched.
    fn nth(&mut self, asker: &str, place: usize) -> Res<bool> {
        let target = self.live.keys().nth(place.wrapping_sub(1)).cloned();
        match target {
            Some(name) if self.active.as_deref() == Some(asker) => self.open(&name, None).map(|()| true),
            _ => Ok(false),
        }
    }

    fn watch_ghost(&mut self, name: &str) {
        self.ghosts.retain(|(_, until)| Instant::now() < *until);
        self.ghosts.push((name.to_string(), Instant::now() + Self::GHOST_WINDOW));
    }

    /// Only a folder listed under exactly `name`: on a disk that takes "Work" for "work", the profile
    /// that was renamed to that must not go as the ghost of its old name.
    fn sweep_ghost(root: &Path, name: &str) {
        if fs::read_dir(root).is_ok_and(|all| all.flatten().any(|e| e.file_name() == name)) {
            let _ = fs::remove_dir_all(root.join(name));
        }
    }

    /// Remove what WebKit wrote back under a name that was just renamed away or deleted. Only
    /// while the name is watched and asleep: making a profile under that name again goes through
    /// `load`, which stops the watch first, so a folder found here was not made by the user.
    fn sweep_ghosts(&self) {
        #[cfg(target_os = "linux")]
        for (name, until) in &self.trims {
            if Instant::now() < *until && !self.live.contains_key(name) {
                quiet::trim(&self.root.join(name));
            }
        }
        for (name, until) in &self.ghosts {
            if Instant::now() < *until && !self.live.contains_key(name) {
                Self::sweep_ghost(&self.root, name);
            }
        }
    }

    /// Every profile folder on disk, sorted.
    // ponytail: re-reads the folder and resends every name on each update. Fine for thousands
    // (measured: sidebar handles 20,000); cache the list if counts go far past that.
    fn names(&self) -> Vec<String> {
        self.sweep_ghosts();
        let mut names: Vec<String> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| valid_name(n))
            .collect();
        names.sort();
        names
    }

    /// `name`, or the profile whose folder that is on a disk that takes "Work" for "work". Awake under both names it
    /// would be on screen twice, and a proxy given to one would not reach the other.
    fn known(&self, name: &str) -> String {
        if self.live.contains_key(name) || !valid_name(name) || !self.root.join(name).exists() {
            return name.to_string();
        }
        // Not `names`: that clears away what turns up under a name just deleted, and this may be a new profile of that name.
        let folders = || fs::read_dir(&self.root).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
        if folders().any(|n| n == name) {
            return name.to_string();
        }
        folders().find(|n| n.eq_ignore_ascii_case(name)).unwrap_or_else(|| name.to_string())
    }

    /// Show `name`, waking it first if it is asleep (see `load`). Creates the profile if new.
    fn open(&mut self, name: &str, url: Option<&str>) -> Res {
        let known = self.known(name);
        let name = known.as_str();
        #[cfg(windows)]
        if self.unmoved(name) && !self.sharing.moving(name) && self.may_use() {
            return self.finish_move(name, true);
        }
        if !self.live.contains_key(name) {
            self.eased_at = None; // one more awake: under pressure, another makes way for it
            // From another device, and never opened here: its logins are put in place first.
            if self.waits(name) {
                return self.place(name, true, url);
            }
        }
        self.load(name, url)?;
        self.queue.retain(|n| n != name);
        self.show(name)?;
        self.evict();
        Ok(())
    }

    /// (Windows) Whether a change of `name`'s proxy left its logins in the other WebView2 folder.
    fn unmoved(&self, name: &str) -> bool {
        let dir = self.root.join(name);
        cfg!(windows) && sharing::pending_move(&dir).is_some_and(|from| from != network::locked(&dir))
    }

    /// (Windows) Bring them over, then wake the profile, and show it if `seen`.
    #[cfg(windows)]
    fn finish_move(&mut self, name: &str, seen: bool) -> Res {
        let Some(from) = sharing::pending_move(&self.root.join(name)) else { return Ok(()) };
        self.yield_read();
        sharing::may_move(true, self.sharing.busy())?;
        self.share_move(name, from, true, seen, None)
    }

    /// Wake `name` without showing it: its page loads hidden, at `url`, else where it was last,
    /// else the home page. Creates the profile if new. Nothing to do if it is awake.
    fn load(&mut self, name: &str, url: Option<&str>) -> Res {
        if !valid_name(name) {
            return Err("Names use letters, digits, - and _ only.".into());
        }
        // The one way to a page: nothing gets around the account here.
        if !self.may_use() {
            return Err("Log in to wisp first.".into());
        }
        if self.live.contains_key(name) {
            return Ok(());
        }
        if self.sharing.moving(name) {
            return Err(format!("{name}'s logins are still being put in place. One moment.").into());
        }
        if self.waits(name) {
            return self.place(name, false, url);
        }
        #[cfg(windows)]
        if self.unmoved(name) {
            return self.finish_move(name, false);
        }
        self.ghosts.retain(|(ghost, _)| ghost != name); // the name is a real profile again
        let dir = self.root.join(name);
        if device_path(&dir) {
            return Err(DEVICE_NAME.into());
        }
        fs::create_dir_all(&dir)?;
        let last = fs::read_to_string(dir.join("last_url")).unwrap_or_default();
        let start = self.account.files.start_page().unwrap_or_else(|| (if self.account.files.google() { "https://www.google.com" } else { HOME }).to_string());
        let url = url.unwrap_or(if last.starts_with("http") { last.trim() } else { &start });
        // The profile's proxy, set before its page loads: a proxy changed on a live store only reaches
        // connections opened afterwards, so editing one puts the profile to sleep first.
        #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
        // A profile with a proxy never opens without it (see network::LOCK).
        let net = network::load_checked(&dir)?;
        // One data folder per profile = separate cookies, storage and cache. Not on Windows: one
        // WebView2 folder per profile would also mean one browser and GPU process per profile.
        // There all profiles share wisp's WebView2 folder, and so those processes, and each
        // gets its own WebView2 profile inside it (below), which keeps site data apart.
        #[cfg(not(windows))]
        let mut ctx = WebContext::new(Some(dir.clone()));
        // Except those with a proxy: WebView2 takes proxy flags per folder, so they have another
        // one, on wisp's relay, which knows each profile's own proxy (`relay`).
        #[cfg(windows)]
        let (env_dir, env_args) = self.environment(name, net.is_on())?;
        #[cfg(windows)]
        self.settle(name, &env_dir);
        #[cfg(windows)]
        if net.is_on() {
            win::second_lock(&env_dir, &dir, &webview2_name(&dir)?);
        }
        #[cfg(windows)]
        let mut ctx = WebContext::new(Some(env_dir));
        let (proxy, owner) = (self.proxy.clone(), name.to_string());
        let (keys, asker) = (self.proxy.clone(), name.to_string());
        let (links, reading, who) = (self.proxy.clone(), self.hub.reading.clone(), name.to_string());
        // Cookies WebView2 forgot while the profile slept. They must be in place before its page is asked
        // for, so then the page comes last, below.
        let kept = self.sharing.session.contains_key(name);
        let builder = WebViewBuilder::new_with_web_context(&mut ctx);
        // macOS: nor before a proxied profile's page has had its ways around the proxy closed.
        let share_route = net.clone();
        let later = kept || cfg!(target_os = "macos") && net.is_on();
        let builder = builder.with_visible(false)
            .with_autoplay(self.bench)
            .with_bounds(self.host.rects(false).1)
            .with_devtools(true)
            .with_initialization_script_for_main_only(PAGE_WINDOWS, false)
            // This profile's userscripts, in every frame. Fixed for the life of the webview: a script
            // changed meanwhile reaches the profile when it next wakes (see `scripthub`).
            .with_initialization_script_for_main_only(self.page_scripts_for(name), false)
            // A link to a `.user.js` is an install, not a page: the profile stays where it is and
            // the sidebar asks. While one is being read, navigation is free again.
            .with_navigation_handler(move |url| {
                // A shared profile is for wisp to open, not for this profile.
                if share::parse_link(&url).is_some() {
                    let _ = links.send_event(Msg::Offer(url, who.clone(), share_route.clone()));
                    return false;
                }
                if userscripts::is_install_url(&url) && !*reading.lock().unwrap() {
                    let _ = links.send_event(Msg::Install(who.clone(), url));
                    return false;
                }
                true
            })
            // Its own device and browser look, kept for the life of the profile (see fingerprint.rs).
            // In every frame: wry's plain call is for the page alone, and a blank frame would tell.
            .with_initialization_script_for_main_only(fingerprint::script(&fingerprint::seed(&dir)?, true), false)
            // Camera and the like: the engine asks the user, for each site. Without this wry tells macOS yes.
            .with_permission_handler(|_| wry::PermissionResponse::Default)
            // Pages are untrusted: this one fixed word is all they can say to wisp.
            .with_ipc_handler(move |request| {
                let word = request.body();
                if word.len() <= 8 {
                    let _ = keys.send_event(Msg::Page(asker.clone(), word.clone()));
                }
            })
            .with_document_title_changed_handler({
                let (proxy, owner) = (self.proxy.clone(), name.to_string());
                move |title| drop(proxy.send_event(Msg::Titled(owner.clone(), title)))
            })
            .with_on_page_load_handler({
                let first = std::cell::Cell::new(cfg!(windows));
                move |event, url| {
                    if matches!(event, PageLoadEvent::Finished) {
                        let _ = proxy.send_event(Msg::Loaded(owner.clone()));
                    } else if cfg!(target_os = "macos") {
                        let _ = proxy.send_event(Msg::There(owner.clone()));
                    } else if first.get() && url.starts_with("http") {
                        first.set(false);
                        let _ = proxy.send_event(Msg::Arrived(owner.clone(), url));
                    }
                }
            });
        // macOS WebKit ignores the data folder, so isolation there comes from a data store
        // of the profile's own (needs macOS 14 or newer).
        #[cfg(target_os = "macos")]
        let builder = {
            use wry::WebViewBuilderExtDarwin;
            let (proxy, owner) = (self.proxy.clone(), name.to_string());
            // Always, so a profile switched back to no proxy drops the old one.
            let way = self.way_out(name, &net)?;
            mac::proxy::apply(&store_id(&dir)?, &way).map_err(|e| format!("Proxy: {e}"))?;
            let builder = builder
                .with_back_forward_navigation_gestures(true)
                .with_data_store_identifier(store_id(&dir)?)
                .with_on_web_content_process_terminate_handler(move || {
                    drop(proxy.send_event(Msg::Died(owner.clone(), "crashed".to_string())))
                });
            // A link preview is a page of its own, without the settings above.
            let builder = builder.with_allow_link_preview(!net.is_on());
            // No AirPlay behind a proxy; only a configuration made before the view can say so.
            let builder = if net.is_on() {
                use wry::WebViewBuilderExtMacos;
                builder.with_webview_configuration(mac::handoff::configuration(store_id(&dir)?).map_err(|e| format!("Proxy: {e}"))?)
            } else {
                builder
            };
            if self.bench { builder.with_initialization_script(mac::MUTE_MEDIA) } else { builder }
        };
        // The browser, language and time zone chosen for it (see identity.rs).
        #[cfg(target_os = "macos")]
        let look = identity::Look::read(&dir);
        #[cfg(target_os = "macos")]
        let builder = match identity::script_of(&dir, net.is_on())? {
            Some(js) => builder.with_initialization_script_for_main_only(js, false),
            None => builder,
        };
        #[cfg(target_os = "macos")]
        let builder = match identity::user_agent(&look.ua) {
            Some(ua) => builder.with_user_agent(ua),
            None => builder,
        };
        // Like a proxied page's, one without WebRTC is asked for only once it is off.
        #[cfg(target_os = "macos")]
        let no_rtc = look.rtc == "off" && !net.is_on();
        #[cfg(target_os = "macos")]
        let later = later || no_rtc;
        // Only makes wry say yes to a download; `mac::downloads` does the rest.
        #[cfg(target_os = "macos")]
        let builder = builder.with_download_started_handler(|_, _| false);
        let builder = if later { builder } else { builder.with_url(url) };
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_initialization_script(PAGE_KEYS).with_initialization_script(PAGE_PULL);
        // Linux: this profile's own WebKit network settings. wry has no login field there, so a
        // proxy that wants one may refuse (`net_note` tells the user).
        #[cfg(target_os = "linux")]
        let builder = if net.is_on() {
            use wry::{ProxyConfig, ProxyEndpoint};
            let host = if net.host.contains(':') { format!("[{}]", net.host) } else { net.host.clone() };
            let endpoint = ProxyEndpoint { host, port: net.port.to_string() };
            builder.with_proxy_config(if net.kind == network::Kind::Socks5 {
                ProxyConfig::Socks5(endpoint)
            } else {
                ProxyConfig::Http(endpoint)
            })
        } else {
            builder
        };
        #[cfg(windows)]
        let builder = {
            use wry::WebViewBuilderExtWindows;
            // These replace wry's own arguments (win::environment repeats them), and must be the
            // same for every profile in one folder.
            let builder = builder.with_profile_name(webview2_name(&dir)?).with_additional_browser_args(env_args);
            // Every browser of these folders says the same about extensions, or WebView2 fails the next one.
            let builder = builder.with_browser_extensions_enabled(true);
            // Never in a profile with a proxy: an extension may change the proxy, and the page would go direct.
            let extensions = self.root.join(EXTENSIONS);
            if !net.is_on() && extensions.is_dir() { builder.with_extensions_path(extensions) } else { builder }
        };
        let view = self.host.attach(builder)?;
        #[cfg(target_os = "macos")]
        let pane = mac::console::Pane::around(&view);
        #[cfg(target_os = "macos")]
        if let Some(pane) = &pane {
            pane.show(false);
        }
        #[cfg(windows)]
        win::remember_data(&view, &dir).map_err(|e| {
            format!("This WebView2 is too old to keep profiles apart ({e}). Update Microsoft Edge WebView2 Runtime.")
        })?;
        #[cfg(windows)]
        if let Some(relay) = self.relay.as_mut().filter(|_| net.is_on()) {
            win::proxy_login(&view, &relay.admit(name, &net))
        } else {
            Ok(())
        }
        .map_err(|e| format!("The proxy login could not be set up ({e})."))?;
        #[cfg(windows)]
        if net.is_on() {
            win::no_other_apps(&view).map_err(|e| {
                format!("Proxy: wisp cannot keep this page from opening other apps ({e}). Update Microsoft Edge WebView2 Runtime.")
            })?;
        }
        #[cfg(target_os = "macos")]
        adblock::apply(&view, Self::blocks_ads(&dir, url));
        #[cfg(not(target_os = "macos"))]
        adblock::apply(&view);
        #[cfg(windows)]
        adblock::set_ads_on(&view, Self::ads_on(&dir));
        if self.lite.contains(name) {
            set_lite(&view, true);
        }
        #[cfg(target_os = "linux")]
        {
            // wry does not surface this signal; without it a crashed profile is a blank page.
            use gtk::glib::prelude::ObjectExt;
            use wry::WebViewExtUnix;
            let (proxy, owner) = (self.proxy.clone(), name.to_string());
            view.webview().connect_local("web-process-terminated", false, move |args| {
                let reason = args
                    .get(1)
                    .and_then(gtk::glib::EnumValue::from_value)
                    .map_or("unknown".to_string(), |(_, reason)| reason.nick().to_string());
                let _ = proxy.send_event(Msg::Died(owner.clone(), reason));
                None
            });
        }
        #[cfg(windows)]
        win::on_crash(&view, self.proxy.clone(), name.to_string());
        #[cfg(target_os = "linux")]
        if self.bench {
            use gtk::glib::object::ObjectType;
            use wry::WebViewExtUnix;
            // SAFETY: the webview is alive; this only sets its muted flag.
            unsafe { webkit2gtk_sys::webkit_web_view_set_is_muted(view.webview().as_ptr(), 1) };
        }
        quiet::hidden(&view);
        let zoom = fs::read_to_string(dir.join("zoom"))
            .ok()
            .and_then(|z| z.trim().parse::<f64>().ok())
            .filter(|z| (Self::ZOOM_MIN..=Self::ZOOM_MAX).contains(z))
            .unwrap_or(1.0);
        if (zoom - 1.0).abs() > 0.01 {
            view.zoom(zoom)?;
        }
        #[cfg(target_os = "macos")]
        if let Err(e) = mac::downloads::allow(&view, name, self.downloads.clone(), self.proxy.clone()) {
            eprintln!("downloads are off: {e}");
        }
        #[cfg(target_os = "macos")]
        if let Err(e) = mac::ask::allow(&view, name, self.proxy.clone()) {
            eprintln!("pages cannot ask anything: {e}");
        }
        #[cfg(target_os = "macos")]
        if net.is_on() {
            mac::proxy::close_side_doors(&view).map_err(|e| format!("Proxy: {e}"))?;
            mac::handoff::close(&view).map_err(|e| format!("Proxy: {e}"))?;
        }
        #[cfg(target_os = "macos")]
        if no_rtc {
            mac::proxy::no_webrtc(&view)?;
        }
        if later {
            if kept {
                let _ = self.bring_back(name, &view); // one it refuses is no reason not to open
            }
            view.load_url(url)?;
            self.sharing.session.remove(name);
        }
        let first = cfg!(windows).then(|| url.to_string());
        let asked = view.url().ok();
        self.live.insert(name.to_string(), Profile { view, #[cfg(target_os = "macos")] pane, _ctx: ctx, used: 0, loading: Some(Instant::now()), first, next: None, asked, pressed: None, pressing: false, zoom, title: Default::default() });
        self.touch(name, "la");
        self.estimate(true);
        Ok(())
    }

    /// Make the awake profile `name` the visible one.
    fn show(&mut self, name: &str) -> Res {
        self.tick += 1;
        let tick = self.tick;
        for (n, p) in &mut self.live {
            p.view.set_visible(n == name)?;
            #[cfg(target_os = "macos")]
            if let Some(pane) = &p.pane {
                pane.show(n == name);
            }
            if n == name {
                p.used = tick;
            }
        }
        if self.active.as_deref() != Some(name) {
            self.previous = self.active.take();
            if let Some(prev) = self.previous.as_ref().and_then(|p| self.live.get(p)).map(|p| &p.view) {
                quiet::hidden(prev);
            }
            if let Some(p) = self.live.get(name) {
                quiet::shown(&p.view);
            }
        }
        self.active = Some(name.to_string());
        Ok(())
    }

    /// Put a profile to sleep, or stop it from waking if it is queued. Its data stays on disk,
    /// and so does the address it was on, so waking it again lands on the same page.
    fn close(&mut self, name: &str) {
        #[cfg(target_os = "macos")]
        mac::ask::closed(name); // first: a page that waits for an answer says nothing
        if let Some(p) = self.live.remove(name) {
            self.keep_session(name, &p.view);
            #[cfg(target_os = "macos")]
            if let Ok(id) = store_id(&self.root.join(name)) {
                mac::quit::hold(id, &p.view);
            }
            self.live.insert(name.to_string(), p);
        }
        self.shut(name);
    }

    /// `close` for good, when wisp ends or the profile's data goes: nothing is kept for its next waking.
    fn shut(&mut self, name: &str) {
        self.queue.retain(|n| n != name);
        self.ledger.save(name); // a sleeping profile's total is on disk at once
        self.keep_title(name);
        #[cfg(target_os = "macos")]
        mac::ask::closed(name);
        #[cfg(target_os = "macos")]
        if mac::downloads::closed(name) {
            let _ = self.ui.evaluate_script("$('dl').hidden = true");
        }
        if let Some(p) = self.live.remove(name) {
            // Only web addresses: a page that has not got far enough to have one keeps the last.
            if let Some(url) = p.address().filter(|u| u.starts_with("http")) {
                let _ = network::write_atomic(&self.root.join(name).join("last_url"), url.as_bytes(), false); // on a full disk the last one stays
            }
            drop(p); // the webview goes first, then its cache
            self.slept(name);
            quiet::trim(&self.root.join(name));
            #[cfg(target_os = "linux")]
            {
                self.trims.retain(|(n, until)| n != name && Instant::now() < *until);
                self.trims.push((name.to_string(), Instant::now() + Self::GHOST_WINDOW));
            }
            self.estimate(false);
        }
        if self.active.as_deref() == Some(name) {
            self.active = None;
        }
    }

    /// What the pool works within, from the settings and the last RAM numbers.
    fn limits(&self) -> pool::Limits {
        pool::Limits {
            max_live: self.max_live,
            floor_kb: self.floor_mb.saturating_mul(1024),
            free_kb: self.free_kb,
            avg_kb: self.avg_kb,
            pressure: self.pressure,
            eased: self.eased_at.is_some_and(|t| t.elapsed() < Self::EASE_AFTER),
        }
    }

    /// Put profiles to sleep as the pool decides. Returns how many.
    fn evict(&mut self) -> usize {
        let awake: Vec<pool::Awake> = self
            .live
            .iter()
            .map(|(name, p)| pool::Awake { name, used: p.used, pinned: self.pinned.contains(name) || downloading(name) })
            .collect();
        let limits = self.limits();
        let asleep = pool::to_sleep(&awake, self.active.as_deref(), &limits);
        for name in &asleep {
            self.close(name);
        }
        if limits.pressure && !asleep.is_empty() {
            self.eased_at = Some(Instant::now());
        }
        asleep.len()
    }

    /// Put every awake profile to sleep except the visible one, pinned ones and those that download; queued
    /// profiles that are not pinned stay asleep too.
    fn sleep_all(&mut self) {
        let asleep: Vec<String> = self
            .live
            .keys()
            .filter(|n| self.active.as_ref() != Some(*n) && !self.pinned.contains(*n) && !downloading(n))
            .cloned()
            .collect();
        for name in &asleep {
            self.close(name);
        }
        self.queue.retain(|n| self.pinned.contains(n));
    }

    /// Whether the window may close now. A download would be lost with it: the first time wisp says so instead,
    /// and closes when asked again within 10 seconds. Not asked on a log out or the Dock's Quit.
    #[cfg(target_os = "macos")]
    fn may_close(&mut self) -> bool {
        let files = mac::downloads::running();
        if files.is_empty() || self.warned.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            return true;
        }
        self.warned = Some(Instant::now());
        let text = if let [file] = &files[..] { format!("{file} is still downloading. Quit again now to stop it.") } else { format!("{} files are still downloading. Quit again now to stop them.", files.len()) };
        self.sync(&text);
        false
    }

    fn close_all(&mut self) {
        self.queue.clear();
        for name in self.live.keys().cloned().collect::<Vec<_>>() {
            self.shut(&name);
        }
        self.ledger.save_all();
    }

    /// Wake what was awake when wisp last closed, pinned profiles first, in `pool::wake_order`.
    /// The first is shown; the rest wake in the background through the queue. Normal runs
    /// only, once, right after `new`.
    fn restore(&mut self) -> Res {
        self.measure();
        let last: Vec<String> = fs::read_to_string(self.root.join(".awake"))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|name| valid_name(name) && self.root.join(name).is_dir())
            .map(String::from)
            .collect();
        // Pinned ones most recently used first too, so if the profile in front last time was
        // pinned it is the one shown.
        let mut pinned: Vec<String> = self.pinned.iter().cloned().collect();
        pinned.sort_by_key(|name| last.iter().position(|l| l == name).unwrap_or(usize::MAX));
        let order = pool::wake_order(&last, &pinned);
        // Every profile shown from here on ranks above every profile woken from the queue.
        self.tick = self.tick.max(order.len() as u64);
        let mut order = order.into_iter();
        let shown = order.next().map_or(Ok(()), |first| self.open(&first, None));
        self.queue.extend(order);
        let woken = self.pump();
        shown.and(woken)
    }

    /// Write `.awake` for the next `restore`: awake profiles, most recently shown first, then
    /// any still waiting to wake.
    fn save_awake(&self) {
        if !self.may_use() {
            return; // nothing was awake, and what was last time is still to come
        }
        let mut awake: Vec<(&String, u64)> = self.live.iter().map(|(n, p)| (n, p.used)).collect();
        awake.sort_by_key(|&(_, used)| std::cmp::Reverse(used));
        let names: Vec<&str> = awake
            .into_iter()
            .map(|(n, _)| n.as_str())
            .chain(self.queue.iter().filter(|n| !self.live.contains_key(*n)).map(String::as_str))
            .collect();
        let _ = network::write_atomic(&self.root.join(".awake"), names.join("\n").as_bytes(), false);
    }

    /// Wake queued profiles in the background: at most `pool::MAX_LOADING` loading at once, and
    /// only while the pool has room. Once nothing is loading and there is still no room, the
    /// rest of the queue stays asleep, so a profile never wakes long after the user's last
    /// action.
    fn pump(&mut self) -> Res {
        loop {
            let loading = self.loading().count();
            let room = pool::can_wake(&self.limits(), self.live.len());
            if !room && loading == 0 {
                self.queue.clear();
            }
            if !room || loading >= pool::MAX_LOADING {
                return Ok(());
            }
            let Some(name) = self.queue.pop_front() else { return Ok(()) };
            if self.live.contains_key(&name) || !self.root.join(&name).is_dir() {
                continue; // woken by hand meanwhile, or deleted
            }
            if (self.waits(&name) || self.unmoved(&name)) && self.sharing.busy() {
                self.queue.push_front(name); // its turn comes when the one before has its logins
                return Ok(());
            }
            self.load(&name, None)?;
            if let Some(p) = self.live.get_mut(&name) {
                // Never shown this session: ranks below every profile that was (see `restore`),
                // and earlier in the queue ranks above later.
                p.used = self.queue.len() as u64 + 1;
            }
        }
    }

    /// Profiles whose first page is still loading.
    fn loading(&self) -> impl Iterator<Item = &String> {
        self.live
            .iter()
            .filter(|(_, p)| p.loading.is_some_and(|t| t.elapsed() < Self::LOAD_TIMEOUT))
            .map(|(name, _)| name)
    }

    /// Send the profile on screen to `url`.
    fn go(&mut self, url: &str) -> Res {
        let Some(p) = self.active.as_deref().and_then(|name| self.live.get_mut(name)) else { return Ok(()) };
        p.view.load_url(url)?;
        p.asked = p.view.url().ok();
        p.next = p.first.is_some().then(|| url.to_string());
        Ok(())
    }

    /// (Windows) A waking profile's first page is here. If it is still the one it woke at although the
    /// user entered another address since, that one was dropped: ask for it again.
    fn arrived(&mut self, name: &str, url: &str) -> Res {
        let Some(p) = self.live.get_mut(name) else { return Ok(()) };
        if let (Some(first), Some(next)) = (p.first.take(), p.next.take())
            && woke_elsewhere(url, &first, &next)
        {
            p.view.load_url(&next)?;
        }
        Ok(())
    }

    /// A page finished loading: RAM grew, so measure and let the pool act.
    fn loaded(&mut self, name: &str) -> Res {
        if let Some(p) = self.live.get_mut(name) {
            p.loading = None;
            // Each finished navigation is a fresh page without the pause and its listener, so a
            // profile that loads or navigates while hidden is quieted again here.
            if self.active.as_deref() != Some(name) {
                quiet::hidden(&p.view);
            }
            if let Some(site) = p.page().and_then(|url| share::origin_of(&url)) {
                let _ = self.account.files.saw(name, &site); // lost: only sites with a cookie are asked
            }
            self.touch(name, "l");
        }
        self.press_page(name, !cfg!(target_os = "macos")); // there `There` said so already
        self.visited(name);
        self.hub_loaded(name);
        self.refresh()
    }

    /// Measure RAM, then put profiles to sleep if the pool says so, else wake queued ones it
    /// has room for. Never both at once, so the pool does not wake one only to sleep another.
    fn refresh(&mut self) -> Res {
        #[cfg(target_os = "macos")]
        {
            mac::quit::let_go_older(mac::quit::HELD_FOR);
            self.forget_stores();
        }
        self.measure();
        if self.evict() > 0 {
            return Ok(());
        }
        self.pump()
    }

    /// When `refresh` should next run: the next measurement, or earlier if a load times out.
    fn due(&self) -> Instant {
        let now = Instant::now();
        self.live
            .values()
            .filter_map(|p| Some(p.loading? + Self::LOAD_TIMEOUT))
            .filter(|&end| end > now)
            .fold(self.measured_at + Self::MEASURE_EVERY, Instant::min)
    }

    /// Read free RAM and wisp's own RAM. Scans every process, so not on every update.
    fn measure(&mut self) {
        self.free_kb = mem::available_kb();
        self.pressure = short_of_memory();
        self.wisp_kb = mem::tree_pss_kb();
        self.avg_kb = match self.live.len() {
            0 => 0,
            n => self.wisp_kb / n as u64,
        };
        self.measured_at = Instant::now();
    }

    /// Until the next measurement, count one profile's average RAM as taken (`woke`) or given
    /// back, so decisions in between do not act twice on the same shortfall.
    fn estimate(&mut self, woke: bool) {
        if self.free_kb == 0 || self.avg_kb == 0 {
            return;
        }
        if woke {
            self.free_kb = self.free_kb.saturating_sub(self.avg_kb).max(1); // 0 would read as unknown
            self.wisp_kb += self.avg_kb;
        } else {
            self.free_kb += self.avg_kb;
            self.wisp_kb = self.wisp_kb.saturating_sub(self.avg_kb);
        }
    }

    /// Ask WebKit to remove the data stores of deleted profiles: right after a delete, then
    /// from `refresh` at most every 5 s, 10 tries per run. One that is gone leaves the list;
    /// one still there after that is tried again next run.
    #[cfg(target_os = "macos")]
    fn forget_stores(&self) {
        use wry::WebViewExtDarwin;
        let due: Vec<[u8; 16]> = {
            let mut pending = self.forget.lock().unwrap();
            pending
                .iter_mut()
                .filter(|(_, (tries, last))| *tries < 10 && last.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)))
                .map(|(id, (tries, last))| {
                    *tries += 1;
                    *last = Some(Instant::now());
                    *id
                })
                .collect()
        }; // unlocked before asking, in case an answer comes straight back
        for id in due {
            let (pending, file) = (self.forget.clone(), self.root.join(".forget"));
            // The answer comes on the main thread. Any error means "not now": WebKit reports
            // a store still in use the same way as any other failure.
            WebView::remove_data_store(&id, move |done| {
                if done.is_ok() {
                    let mut pending = pending.lock().unwrap();
                    pending.remove(&id);
                    Self::save_forget(&file, &pending);
                }
            });
        }
    }

    /// Write the ids waiting in `forget` to `file`, 16 bytes each; no file when none wait.
    #[cfg(target_os = "macos")]
    fn save_forget(file: &Path, pending: &Forget) {
        let _ = if pending.is_empty() {
            fs::remove_file(file)
        } else {
            network::write_atomic(file, &pending.keys().flatten().copied().collect::<Vec<u8>>(), false)
        };
    }

    /// Windows: the WebView2 folder `name` opens in and the arguments of its browser. `proxied`:
    /// the one of profiles with a proxy; its connections then go through the proxy saved for it,
    /// and nowhere if there is none (yet).
    #[cfg(windows)]
    fn environment(&mut self, name: &str, proxied: bool) -> Res<(PathBuf, String)> {
        if !proxied {
            return Ok(win::environment(&self.root, None, self.bench)?);
        }
        let mut net = network::load(&self.root.join(name));
        if !net.is_on() {
            net = network::Proxy { kind: network::Kind::Http, host: "127.0.0.1".into(), port: 1, ..Default::default() };
        }
        let relay = match &mut self.relay {
            Some(relay) => relay,
            none => {
                // A second lock: whatever a page thinks of, this browser has nobody to ask for a name.
                if !win::set_dns(&win::relay_env(&self.root), Some(dns::NOWHERE), Duration::from_secs(4)) {
                    eprintln!("wisp: the browser for proxies could still look up names by itself");
                }
                none.insert(relay::Relay::start(&self.root).map_err(|e| format!("wisp could not start its relay for proxies: {e}"))?)
            }
        };
        Ok(win::environment(&self.root, Some(&relay.admit(name, &net)), self.bench)?)
    }

    fn active_view(&self) -> Option<&WebView> {
        self.live.get(self.active.as_deref()?).map(|p| &p.view)
    }

    /// (macOS) What the data store of `name` is to connect through: the relay, which goes through its
    /// proxy, asks the DNS service or only counts; else nothing. A store that went through the relay
    /// stays there until wisp starts again, for WebKit keeps to it.
    ///
    /// The relay knows a profile by its data store, not its name: a name can pass to another profile
    /// while a store still holds the login.
    #[cfg(target_os = "macos")]
    fn way_out(&mut self, name: &str, net: &network::Proxy) -> Res<network::Proxy> {
        let dir = self.root.join(name);
        let key = traffic::id_hex(&store_id(&dir)?);
        self.ledger.track(name, &key, &dir);
        if !net.is_on() && self.dns.1.is_empty() && !self.count_all.1 && !self.relayed.contains(&key) {
            return Ok(net.clone());
        }
        let doh = (!net.is_on() && !self.dns.1.is_empty()).then(|| self.doh.get_or_insert_with(|| Arc::new(dns::Doh::new(&self.dns.1))).clone());
        let relay = match &mut self.relay {
            Some(relay) => relay,
            none => {
                let mut relay = relay::Relay::start(&self.root).map_err(|e| format!("wisp could not start its relay, so the page does not load: {e}"))?;
                relay.count_in(self.traffic.clone());
                none.insert(relay)
            }
        };
        self.relayed.insert(key.clone());
        Ok(match doh {
            _ if net.is_on() => relay.admit(&key, net),
            Some(doh) => relay.admit_direct(&key, &doh),
            None => relay.admit_plain(&key),
        })
    }

    /// The name the relay has for a profile.
    #[cfg(any(windows, target_os = "macos"))]
    fn relay_key(&self, name: &str) -> String {
        #[cfg(target_os = "macos")]
        return fs::read(self.root.join(name).join("store_id")).ok().and_then(|id| <[u8; 16]>::try_from(id).ok()).map_or_else(String::new, |id| traffic::id_hex(&id));
        #[cfg(windows)]
        name.to_string()
    }

    /// Open `name`'s page again, if it has one: what it sees of the browser is set when its view is made.
    #[cfg(target_os = "macos")]
    fn again(&mut self, name: &str) -> Res {
        if !self.live.contains_key(name) {
            return Ok(());
        }
        let visible = self.active.as_deref() == Some(name);
        self.close(name);
        if visible { self.open(name, None) } else { self.load(name, None) }
    }

    /// Send the sidebar the identity of `name`, for its dialog.
    #[cfg(target_os = "macos")]
    fn look_shown(&self, name: &str) {
        let dir = self.root.join(name);
        let l = identity::Look::read(&dir);
        let text = userscripts::js_string;
        let _ = self.ui.evaluate_script(&format!("looked({},{},{},{},{},{},{})", text(name), text(&l.ua), text(&l.lang), text(&l.tz), text(&l.tz_auto), text(&l.rtc), network::settings(&dir).is_on()));
    }

    /// `name\tua\tlang\ttz\trtc` from the identity dialog.
    #[cfg(target_os = "macos")]
    fn set_look(&mut self, fields: &str) -> Res {
        let [name, ua, lang, tz, rtc] = fields.split('\t').collect::<Vec<_>>()[..] else { return Err("Something is missing from the identity form.".into()) };
        let dir = self.root.join(name);
        if !valid_name(name) || !dir.is_dir() {
            return Err(format!("There is no profile named {name}.").into());
        }
        for (file, value) in [("lang", lang), ("tz", tz), ("ua", ua), ("rtc", rtc)] {
            if !value.is_empty() && !identity::valid(file, value) {
                return Err(if file == "tz" { "Write a timezone like Europe/Paris." } else { "Write a language like en-US." }.into());
            }
        }
        let old = identity::Look::read(&dir);
        let net = network::load(&dir);
        let mut new = identity::Look { ua: ua.into(), lang: lang.into(), tz: tz.into(), rtc: rtc.into(), ..old.clone() };
        // Following a proxy means nothing without one.
        if new.tz == "auto" && !net.is_on() {
            new.tz.clear();
        }
        if new.tz != "auto" {
            (new.tz_auto, new.geo) = Default::default();
        }
        if new.tz == "auto" && new.tz_auto.is_empty() {
            self.find_exit(name, net);
        }
        if new == old {
            return Ok(());
        }
        new.save(&dir)?;
        self.touch(name, "s");
        self.again(name)
    }

    /// Ask, through `proxy`, where it comes out; the answer is `Msg::Exit`.
    #[cfg(target_os = "macos")]
    fn find_exit(&self, name: &str, proxy: network::Proxy) {
        let (tx, name) = (self.proxy.clone(), name.to_string());
        std::thread::spawn(move || {
            let found = identity::exit(&proxy);
            let _ = tx.send_event(Msg::Exit(name, proxy, found));
        });
    }

    #[cfg(target_os = "macos")]
    fn exit_found(&mut self, name: &str, asked: &network::Proxy, found: Result<identity::Exit, String>) -> Res {
        let dir = self.root.join(name);
        let now = network::settings(&dir);
        // The proxy changed meanwhile, or the profile is gone.
        if !now.is_on() || (now.kind, &now.host, now.port, &now.user) != (asked.kind, &asked.host, asked.port, &asked.user) {
            return Ok(());
        }
        let exit = found.map_err(|e| format!("{name}: could not find the proxy's timezone. {e}"))?;
        let old = identity::Look::read(&dir);
        let new = identity::Look { tz: "auto".into(), tz_auto: exit.zone, geo: exit.geo, ..old.clone() };
        if new == old {
            return Ok(());
        }
        new.save(&dir)?;
        self.touch(name, "s");
        self.look_shown(name);
        self.again(name)
    }

    /// (macOS) The proxy of `name` became `net`: a zone that followed the old one is not kept.
    #[cfg(target_os = "macos")]
    fn follow(&mut self, name: &str, net: &network::Proxy) -> Res {
        let dir = self.root.join(name);
        let mut look = identity::Look::read(&dir);
        if look.tz != "auto" {
            return Ok(());
        }
        (look.tz_auto, look.geo) = Default::default();
        if net.is_on() {
            self.find_exit(name, net.clone());
        } else {
            look.tz.clear();
        }
        Ok(look.save(&dir)?)
    }

    /// The sidebar's DNS choice: "" is the system's own, anything else is tried first.
    #[cfg(any(windows, target_os = "macos"))]
    fn set_dns(&mut self, typed: &str) -> Res {
        if typed.is_empty() {
            if let Err(e) = fs::remove_file(self.root.join(Self::DNS))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
            self.dns.0.clear();
            return Ok(());
        }
        let url = dns::clean(typed).ok_or("Type the address of a DNS over HTTPS service, like dns.example.com.")?;
        if !std::mem::replace(&mut self.dns.2, true) {
            let tx = self.proxy.clone();
            std::thread::spawn(move || {
                let tried = dns::check(&url);
                let _ = tx.send_event(Msg::Dns(url, tried));
            });
        }
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn dns_tried(&mut self, url: String, tried: Result<(), String>) -> Res {
        self.dns.2 = false;
        tried?;
        fs::write(self.root.join(Self::DNS), &url)?;
        self.dns.0 = url;
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn ads_on(dir: &Path) -> BTreeSet<String> {
        fs::read_to_string(dir.join(Self::ADS_ON)).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
    }

    /// (macOS) Whether the page at `url` in the profile folder `dir` is to have the ad lists.
    #[cfg(target_os = "macos")]
    fn blocks_ads(dir: &Path, url: &str) -> bool {
        crate::rules::site_of(url).is_none_or(|site| !Self::ads_on(dir).contains(&site))
    }

    /// Let the site that `name` is on show its ads there from now on, or stop them again: some sites
    /// do not work without.
    #[cfg(any(windows, target_os = "macos"))]
    fn set_ads(&mut self, name: &str, show: bool) -> Res {
        let Some(p) = self.live.get(name) else { return Ok(()) };
        let Some(site) = p.page().and_then(|url| crate::rules::site_of(&url)) else { return Err("Open a page first.".into()) };
        let dir = self.root.join(name);
        let mut sites = Self::ads_on(&dir);
        if show { sites.insert(site) } else { sites.remove(&site) };
        network::write_atomic(&dir.join(Self::ADS_ON), sites.iter().map(String::as_str).collect::<Vec<_>>().join("\n").as_bytes(), false)?;
        self.touch(name, "s");
        let Some(p) = self.live.get(name) else { return Ok(()) };
        #[cfg(windows)]
        adblock::set_ads_on(&p.view, sites);
        #[cfg(target_os = "macos")]
        adblock::apply(&p.view, !show);
        p.view.reload()?;
        Ok(())
    }

    /// For the sidebar, by profile: 0 or more ads and trackers stopped on its page, or -1 where they show.
    fn ads(&self) -> String {
        #[cfg(windows)]
        let all: Vec<String> = self
            .live
            .iter()
            .filter_map(|(name, p)| {
                let site = crate::rules::site_of(&p.view.url().ok()?)?;
                Some(format!("{name:?}:{}", adblock::stopped(&p.view, &site).map_or(-1, i64::from)))
            })
            .collect();
        // macOS: WebKit says nothing of what its lists stopped, so the number is always 0.
        #[cfg(target_os = "macos")]
        let all: Vec<String> = self
            .live
            .iter()
            .filter_map(|(name, p)| {
                let url = p.page().filter(|url| url.starts_with("http"))?;
                Some(format!("{name:?}:{}", if Self::blocks_ads(&self.root.join(name), &url) { 0 } else { -1 }))
            })
            .collect();
        #[cfg(target_os = "linux")]
        let all: Vec<String> = Vec::new();
        all.join(",")
    }

    /// Turn a profile's marker file `flag` on or off, and its set to match.
    fn mark(&mut self, name: &str, flag: &str, on: bool) -> Res {
        let dir = self.root.join(name);
        if !valid_name(name) || !dir.is_dir() {
            return Err(format!("There is no profile named {name}.").into());
        }
        if on {
            fs::write(dir.join(flag), "")?;
        } else if let Err(e) = fs::remove_file(dir.join(flag))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e.into());
        }
        let set = if flag == Self::PINNED { &mut self.pinned } else { &mut self.lite };
        if on {
            set.insert(name.to_string());
        } else {
            set.remove(name);
        }
        self.touch(name, "s");
        Ok(())
    }

    /// Read `name`'s saved proxy (without its password) into `net`, or drop it from there if it has none.
    fn remember_net(&mut self, name: &str) {
        let proxy = network::settings(&self.root.join(name));
        if proxy.is_on() {
            self.net.insert(name.to_string(), proxy);
        } else {
            self.net.remove(name);
        }
    }

    /// Tell the sidebar how a proxy test ended: "Connected in 142 ms", or why not.
    fn net_result(&self, id: &str, result: &Result<u32, String>) {
        let (ok, text) = match result {
            Ok(ms) => (true, format!("Connected in {ms} ms")),
            Err(why) => (false, why.clone()),
        };
        let _ = self.ui.evaluate_script(&format!("netresult({id:?},{ok},{text:?})"));
    }

    /// A line the sidebar shows while the visible profile's proxy cannot do all it was set up for.
    fn net_note(&self) -> String {
        #[cfg(target_os = "linux")]
        if self.active.as_ref().and_then(|name| self.net.get(name)).is_some_and(|net| !net.user.is_empty()) {
            return "Linux connects to this profile's proxy without its login, so the proxy may refuse.".to_string();
        }
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(name) = &self.active
            && let Some(why) = self.relay.as_ref().and_then(|relay| relay.trouble(&self.relay_key(name)))
        {
            if self.net.contains_key(name) {
                return format!("{name}'s proxy is not working, so its pages do not load: {why} wisp never goes around it.");
            }
            if why.starts_with("The DNS service") {
                return format!("Pages do not load. {why}");
            }
        }
        String::new()
    }

    /// What a proxied profile's mark says: its proxy, and on Windows how much went through it.
    fn net_label(&self, name: &str, net: &network::Proxy) -> String {
        #[cfg(windows)]
        if let Some(bytes) = self.relay.as_ref().map(|r| r.bytes(name)).filter(|&b| b > 0) {
            return format!("{}, {:.1} MB since wisp started", net.label(), bytes as f64 / 1e6);
        }
        let _ = name;
        net.label()
    }

    /// The data counts as the sidebar reads them; per profile [this run, every run].
    fn data_json(&self) -> String {
        let rows: Vec<String> = self.ledger.counts().iter().map(|(name, now, all)| format!("{name:?}:[{now},{all}]")).collect();
        #[cfg(target_os = "macos")]
        let counting = self.count_all.1 || !self.relayed.is_empty() || !self.net.is_empty();
        #[cfg(not(target_os = "macos"))]
        let counting = false;
        format!(
            "{{can:{},counting:{counting},every:{},restart:{},now:{},all:{},rows:{{{}}}}}",
            cfg!(target_os = "macos"),
            self.count_all.0,
            self.count_all.0 != self.count_all.1,
            self.ledger.grand_session(),
            self.ledger.grand_total(),
            rows.join(",")
        )
    }

    /// Send the open Data panel its profile's biggest sites. Host names, so `{:?}` is good JS for them.
    fn push_sites(&self) {
        let Some(name) = &self.data_open else { return };
        let sites: Vec<String> = self.ledger.top(name, 20).iter().map(|(site, bytes)| format!("[{site:?},{bytes}]")).collect();
        let _ = self.ui.evaluate_script(&format!("datasites({name:?},[{}])", sites.join(",")));
    }

    /// Every few seconds: write the totals that changed, and show new numbers if bytes moved.
    fn data_tick(&mut self) {
        if Instant::now() < self.data_at {
            return;
        }
        self.data_at = Instant::now() + Self::DATA_EVERY;
        self.ledger.save_if_due();
        if self.traffic.take_changed() {
            let _ = self.ui.evaluate_script(&format!("setData({})", self.data_json()));
            self.push_sites();
        }
    }

    /// A profile goes from this device, with everything of it that is here.
    fn remove(&mut self, name: &str) -> Res {
        self.yield_read();
        self.shut(name);
        self.sharing.session.remove(name);
        #[cfg(any(windows, target_os = "macos"))]
        {
            let key = self.relay_key(name);
            if let Some(relay) = &mut self.relay {
                relay.dismiss(&key);
            }
        }
        // What it moved stays in the total of all profiles.
        self.ledger.delete(name);
        if self.data_open.as_deref() == Some(name) {
            self.data_open = None;
        }
        self.drop_store(name);
        // Out of sight at once and whole, then for good: wisp may be killed in between.
        match self.account.files.discard(Some(name)) {
            Ok(()) => self.account.files.empty_trash(),
            Err(_) => {
                let dir = self.root.join(name);
                network::forget(&dir); // the stored password too: it may live outside the folder
                fs::remove_dir_all(&dir)?;
            }
        }
        self.watch_ghost(name);
        self.pinned.remove(name);
        self.lite.remove(name);
        self.net.remove(name);
        self.hub.library.profile_changed(name, None);
        Ok(())
    }

    /// Sign a profile out of every site. It gets a new, empty data store, so nothing is left behind: no
    /// cookies, site storage, cache or workers. Its name, settings and last address stay.
    #[cfg(target_os = "macos")]
    fn clear_data(&mut self, name: &str) -> Res {
        if self.sharing.moving(name) {
            return Err(format!("{name}'s logins are still being put in place. One moment.").into());
        }
        self.account.files.cleared(name)?;
        let (awake, shown) = (self.live.contains_key(name), self.active.as_deref() == Some(name));
        self.shut(name);
        self.sharing.session.remove(name);
        self.drop_store(name);
        for file in ["store_id", "history"] {
            let file = self.root.join(name).join(file);
            if file.exists() {
                fs::remove_file(file)?;
            }
        }
        self.touch(name, "sl");
        if shown {
            self.open(name, None)?;
        } else if awake {
            self.load(name, None)?;
        }
        Ok(())
    }

    /// Have the profile's site data removed, which is not in its folder.
    #[cfg_attr(target_os = "linux", allow(clippy::unused_self))]
    fn drop_store(&self, name: &str) {
        let dir = self.root.join(name);
        // On macOS the site data lives outside the folder; remove it as well, once
        // WebKit lets go of it. Its id is saved first, since the folder goes now.
        #[cfg(target_os = "macos")]
        {
            self.drop_next_store(name);
            if let Some(id) = fs::read(dir.join("store_id")).ok().and_then(|id| <[u8; 16]>::try_from(id).ok()) {
                self.retire_store(id, None);
            }
            self.forget_stores();
        }
        // Windows: the profile's site data is in the shared WebView2 folder.
        #[cfg(windows)]
        if let Ok(data) = fs::read_to_string(dir.join(win::DATA_FILE)) {
            win::forget(&self.root, Path::new(data.trim()));
        }
        let _ = dir;
    }

    /// (macOS) The logins of `name` are written to `store`: it becomes the profile's, with `net`, and
    /// the old one goes. When that cannot be saved, the profile stays as it was.
    #[cfg(target_os = "macos")]
    fn take_store(&mut self, name: &str, store: [u8; 16], net: &network::Proxy) -> Res {
        let dir = self.root.join(name);
        let old = fs::read(dir.join("store_id")).ok().and_then(|id| <[u8; 16]>::try_from(id).ok());
        if let Err(e) = network::take_store(&dir, store, net) {
            self.drop_next_store(name);
            return Err(format!("{name} keeps its logins, but its proxy could not be saved ({e}). Set it again in its Network settings.").into());
        }
        // Not at once: should wisp be killed before the new store is on disk, the old one is still there.
        if let Some(id) = old {
            self.retire_store(id, Some(Instant::now() + mac::quit::HELD_FOR));
        }
        self.remember_net(name);
        self.touch(name, "s");
        Ok(())
    }

    /// (macOS) Have the data store `id` removed: at once, or not before `after`.
    #[cfg(target_os = "macos")]
    fn retire_store(&self, id: [u8; 16], after: Option<Instant>) {
        mac::quit::let_go(&id);
        let mut pending = self.forget.lock().unwrap();
        pending.insert(id, (0, after));
        Self::save_forget(&self.root.join(".forget"), &pending);
    }

    /// (macOS) A move of `name` that did not end left a store that is not the profile's: have it removed.
    #[cfg(target_os = "macos")]
    fn drop_next_store(&self, name: &str) {
        let dir = self.root.join(name);
        let file = dir.join(network::NEXT_STORE);
        let Some(id) = fs::read(&file).ok().and_then(|id| <[u8; 16]>::try_from(id).ok()) else { return };
        if fs::read(dir.join("store_id")).ok().is_none_or(|own| own != id) {
            self.retire_store(id, None);
        }
        let _ = fs::remove_file(file);
    }

    /// Give `old` the name `new`, which is free, with everything that goes by its name.
    fn rename(&mut self, old: &str, new: &str) -> Res {
        self.yield_read();
        let reopen = self.active.as_deref() == Some(old);
        self.close(old);
        #[cfg(windows)]
        if let Some(relay) = &mut self.relay {
            relay.dismiss(old);
        }
        fs::rename(self.root.join(old), self.root.join(new))?;
        self.ledger.rename(old, new, &self.root.join(new)); // its `data` file moved with the folder
        if self.data_open.as_deref() == Some(old) {
            self.data_open = Some(new.to_string());
        }
        self.ghosts.retain(|(ghost, _)| ghost != new);
        self.watch_ghost(old);
        if let Some(list) = self.sharing.session.remove(old) {
            self.sharing.session.insert(new.to_string(), list);
        }
        if self.previous.as_deref() == Some(old) {
            self.previous = Some(new.to_string());
        }
        self.hub.library.profile_changed(old, Some(new));
        self.share_source_renamed(old, new);
        // The marker files moved with the folder.
        for set in [&mut self.pinned, &mut self.lite] {
            if set.remove(old) {
                set.insert(new.to_string());
            }
        }
        // So did the network files; the Keychain keeps the password under the store id.
        if let Some(net) = self.net.remove(old) {
            self.net.insert(new.to_string(), net);
        }
        self.touch(new, "s");
        if reopen {
            self.open(new, None)?;
        }
        Ok(())
    }

    fn on_ui(&mut self, msg: &str) -> Res {
        let (cmd, arg) = msg.split_once(':').unwrap_or((msg, ""));
        if self.account_cmd(cmd, arg) || (!self.may_use() && !matches!(cmd, "ready" | "drag" | "press_have")) {
            return Ok(());
        }
        // A page that waits for an answer goes nowhere else.
        #[cfg(target_os = "macos")]
        if matches!(cmd, "go" | "back" | "fwd" | "reload") {
            if mac::ask::refuse(|name| self.active.as_deref() == Some(name)) {
                let _ = self.ui.evaluate_script("asks(0)");
            }
        }
        match cmd {
            "open" => self.open(arg, None)?,
            "close" => self.close(arg),
            // On Windows WebView2 keeps site data in the shared `.webview2` folder, never in the
            // profile's own, so deleting or renaming that one is not blocked by a running page.
            "del" if valid_name(arg) => {
                if self.sharing.moving(arg) {
                    return Err(format!("{arg}'s logins are still being put in place. One moment.").into());
                }
                self.account.files.deleting(arg)?;
                self.remove(arg)?;
            }
            #[cfg(target_os = "macos")]
            "cleardata" if valid_name(arg) && self.root.join(arg).is_dir() => self.clear_data(arg)?,
            "ren" => {
                let (old, new) = arg.split_once(':').ok_or("bad rename")?;
                if !valid_name(old) || !valid_name(new) {
                    return Err("Names use letters, digits, - and _ only.".into());
                }
                // On a disk that takes "Work" for "work", that is this profile's own folder.
                let own = new != old && new.eq_ignore_ascii_case(old) && !self.names().iter().any(|n| n == new);
                if device_path(&self.root.join(new)) {
                    return Err(DEVICE_NAME.into());
                }
                if !own && self.root.join(new).exists() {
                    return Err(format!("A profile named {new} already exists. Pick another name.").into());
                }
                if self.sharing.moving(old) {
                    return Err(format!("{old}'s logins are still being put in place. One moment.").into());
                }
                self.rename(old, new)?;
            }
            "newprofile" => {
                let (name, net) = network::parse(arg)?;
                // WebKitGTK may have written a folder back under a name just deleted: not a profile.
                self.sweep_ghosts();
                let dir = self.root.join(&name);
                if device_path(&dir) {
                    return Err(DEVICE_NAME.into());
                }
                if dir.exists() {
                    return Err(format!("A profile named {name} already exists. Pick another name.").into());
                }
                fs::create_dir_all(&dir)?;
                if let Err(e) = network::save(&dir, &net) {
                    network::forget(&dir);
                    let _ = fs::remove_dir_all(&dir); // made a moment ago, nothing of the user's in it
                    return Err(e.into());
                }
                self.remember_net(&name);
                self.open(&name, None)?;
            }
            "netget" if valid_name(arg) && self.root.join(arg).is_dir() => {
                let dir = self.root.join(arg);
                let net = network::settings(&dir);
                let port = if net.is_on() { net.port.to_string() } else { String::new() };
                self.net_edit = Some(arg.to_string());
                let js = format!(
                    "netconfig({arg:?},{:?},{:?},{port:?},{:?},{})",
                    net.kind.word(),
                    net.host,
                    net.user,
                    network::has_secret(&dir)
                );
                self.ui.evaluate_script(&js)?;
            }
            "netget" => return Err(format!("There is no profile named {arg}.").into()),
            "netset" => {
                let (name, net) = network::parse(arg)?;
                let dir = self.root.join(&name);
                if !dir.is_dir() {
                    return Err(format!("There is no profile named {name}.").into());
                }
                if self.sharing.moving(&name) {
                    return Err(format!("{name}'s logins are still being put in place. One moment.").into());
                }
                // Windows: a profile that gets a proxy, or loses it, moves to another WebView2 folder.
                #[cfg(windows)]
                let was = network::locked(&dir);
                #[cfg(windows)]
                let plan = sharing::plan(sharing::pending_move(&dir), was, net.is_on(), dir.join(win::DATA_FILE).exists());
                // Windows: the porter has one job at a time. Before anything changes.
                #[cfg(windows)]
                if matches!(plan, sharing::Plan::Move { .. }) {
                    self.yield_read();
                    sharing::may_move(true, self.sharing.busy())?;
                }
                // Windows: the logins of an awake profile that is about to move (below) are read now,
                // from the page they are in use on. If that fails, nothing has changed yet.
                #[cfg(windows)]
                let list = match self.live.get(&name) {
                    Some(p) if matches!(plan, sharing::Plan::Move { .. }) => {
                        let list = sharing::cookies(&p.view);
                        Some(list.map_err(|e| format!("Nothing was changed: {name} did not hand over its logins ({e}). Put it to sleep and try again."))?)
                    }
                    _ => None,
                };
                // macOS: WebKit keeps to the way out a data store first had, so a proxy set or changed on a
                // used one is not obeyed, for new connections either. The profile gets a new store, and its
                // logins go along. (One that waits for the account gets one when they are put in place. Taking
                // a proxy off needs none of this: going direct is what is asked for.)
                #[cfg(target_os = "macos")]
                let moved = network::changes(&dir, &net);
                #[cfg(target_os = "macos")]
                if net.is_on() && !self.keeps_store && dir.join("store_id").is_file() && !self.waits(&name) && network::changes(&dir, &net) {
                    self.yield_read();
                    sharing::may_move(true, self.sharing.busy())?;
                    let (wake, seen) = (self.live.contains_key(&name), self.active.as_deref() == Some(name.as_str()));
                    let net = network::with_stored_pass(&dir, net).map_err(|e| format!("Nothing was changed: the stored proxy password could not be read ({e})."))?;
                    if let Some(p) = self.live.get(&name) {
                        let list = sharing::cookies(&p.view).map_err(|e| format!("Nothing was changed: {name} did not hand over its logins ({e}). Put it to sleep and try again."))?;
                        self.shut(&name);
                        self.sharing.keep(&name, list, true);
                    }
                    // From here on it does not open without a proxy, also when the move fails or wisp ends in it.
                    self.account.files.lock(&name)?;
                    self.touch(&name, "s");
                    self.follow(&name, &net)?;
                    return self.share_move(&name, false, wake, seen, Some(net));
                }
                // Windows: on disk before the setting changes, so that a move cut short is finished later.
                #[cfg(windows)]
                if let sharing::Plan::Move { from } = plan {
                    sharing::mark_move(&dir, from)?;
                }
                #[cfg(target_os = "macos")]
                let asked = network::with_stored_pass(&dir, net.clone()).unwrap_or_else(|_| net.clone());
                network::save(&dir, &net)?; // a password of `network::KEEP` leaves the stored one
                #[cfg(target_os = "macos")]
                if moved {
                    self.follow(&name, &asked)?;
                }
                self.remember_net(&name);
                self.touch(&name, "s");
                // Windows: the logins go along. Saved first, so it cannot open the old way again.
                #[cfg(windows)]
                if let sharing::Plan::Move { from } = plan {
                    let (wake, seen) = (self.live.contains_key(&name), self.active.as_deref() == Some(name.as_str()));
                    self.shut(&name);
                    if let Some(list) = list {
                        self.sharing.keep(&name, list, true);
                    }
                    if !net.is_on()
                        && let Some(relay) = &mut self.relay
                    {
                        relay.dismiss(&name);
                    }
                    return self.share_move(&name, from, wake, seen, None);
                }
                #[cfg(windows)]
                if plan == sharing::Plan::Back {
                    sharing::end_move(&dir);
                }
                // A proxy changed on a live store only reaches new connections: sleep, then wake.
                if self.live.contains_key(&name) {
                    let visible = self.active.as_deref() == Some(name.as_str());
                    self.close(&name);
                    if visible {
                        self.open(&name, None)?;
                    } else if self.pinned.contains(&name) {
                        self.load(&name, None)?; // pinned profiles stay awake
                    }
                }
            }
            "nettest" => {
                let (id, fields) = arg.split_once('\t').ok_or("Something is missing from the proxy form.")?;
                let id = id.to_string();
                match network::parse_proxy(fields) {
                    // The dialog is waiting for this id: answer it, not the error line.
                    Err(why) => self.net_result(&id, &Err(why)),
                    Ok(mut net) => {
                        if net.pass == network::KEEP {
                            let stored = self.net_edit.as_ref().map(|name| network::load(&self.root.join(name)));
                            net.pass = stored.map(|stored| stored.pass).unwrap_or_default();
                        }
                        let tx = self.proxy.clone();
                        std::thread::spawn(move || {
                            let _ = tx.send_event(Msg::NetTest(id, network::test(&net)));
                        });
                    }
                }
            }
            "pin" => self.mark(arg, Self::PINNED, true)?,
            "unpin" => {
                self.mark(arg, Self::PINNED, false)?;
                self.evict();
            }
            "lite" | "unlite" => {
                let on = cmd == "lite";
                self.mark(arg, Self::LITE, on)?;
                if let Some(p) = self.live.get(arg) {
                    set_lite(&p.view, on);
                    p.view.reload()?; // the rule list applies from the next load
                }
            }
            #[cfg(any(windows, target_os = "macos"))]
            "dns" => self.set_dns(arg)?,
            "data" if valid_name(arg) => {
                self.data_open = Some(arg.to_string());
                self.push_sites();
            }
            "dataclose" => self.data_open = None,
            #[cfg(target_os = "macos")]
            "countall" => {
                let file = self.root.join(Self::COUNT_ALL);
                if arg == "1" {
                    fs::write(file, "1")?;
                } else if file.exists() {
                    fs::remove_file(file)?;
                }
                self.count_all.0 = arg == "1";
            }
            #[cfg(target_os = "macos")]
            "lookget" => self.look_shown(arg),
            #[cfg(target_os = "macos")]
            "look" => self.set_look(arg)?,
            #[cfg(target_os = "macos")]
            "lookexit" => {
                let net = network::load_checked(&self.root.join(arg))?;
                self.find_exit(arg, net);
            }
            #[cfg(any(windows, target_os = "macos"))]
            "ads" | "noads" => self.set_ads(arg, cmd == "ads")?,
            "sleepall" => self.sleep_all(),
            "max" => {
                self.max_live = arg.parse().map_err(|_| "The limit must be a whole number, or 0 for no limit.")?;
                fs::write(self.root.join(".max_live"), self.max_live.to_string())?;
                self.evict();
            }
            "floor" => {
                self.floor_mb = arg.parse().map_err(|_| "The free RAM floor must be a whole number of MB, or 0 for none.")?;
                fs::write(self.root.join(".floor_mb"), self.floor_mb.to_string())?;
                self.evict();
            }
            // A share link in the address box is a profile to add, not a page.
            "go" if self.share_address(arg) => {}
            "go" => self.go(arg)?,
            // Find in page, forwards or backwards: window.find(text, match case, backwards, wrap).
            // `{arg:?}` is a JS string literal (see `sync`), so the text cannot run as script.
            "seekf" | "seekb" => {
                let js = format!("window.find({arg:?},false,{},true)", cmd == "seekb");
                self.active_view().map(|v| v.evaluate_script(&js)).transpose()?;
            }
            "back" => drop(self.active_view().map(|v| v.evaluate_script("history.back()")).transpose()?),
            "fwd" => drop(self.active_view().map(|v| v.evaluate_script("history.forward()")).transpose()?),
            "reload" => drop(self.active_view().map(|v| v.reload()).transpose()?),
            "console" => {
                if let Some(view) = self.active_view() {
                    #[cfg(target_os = "macos")]
                    if mac::console::is_open(view) { mac::console::close(view) } else { mac::console::open(view) }
                    #[cfg(not(target_os = "macos"))]
                    view.open_devtools();
                }
            }
            // The answer to a page's question: its number, "yes" or "no", "hush" or nothing, and the text.
            #[cfg(target_os = "macos")]
            "said" => {
                let mut said = arg.splitn(4, '\t');
                let number = said.next().and_then(|n| n.parse().ok()).ok_or("bad answer")?;
                let (yes, hush) = (said.next() == Some("yes"), said.next() == Some("hush"));
                mac::ask::reply(number, yes.then(|| said.next().unwrap_or_default()), hush);
                self.active_view().map(WebView::focus).transpose()?;
            }
            #[cfg(target_os = "macos")]
            "dl_stop" => drop(mac::downloads::stop(arg)),
            #[cfg(target_os = "macos")]
            "dl_show" => {
                if let Some(file) = &self.saved {
                    std::process::Command::new("/usr/bin/open").arg("-R").arg(file).spawn()?;
                }
            }
            // The sidebar's top strip on macOS, under the traffic lights, moves the window.
            "drag" => self.host.window.drag_window()?,
            _ => {
                // "ready" and anything unknown: just re-render; the hub knows its own commands.
                if !self.press_cmd(cmd, arg)? && !self.library_cmd(cmd, arg)? && !self.bundle_cmd(cmd, arg) && !self.share_cmd(cmd, arg) {
                    self.hub_cmd(cmd, arg)?;
                }
            }
        }
        Ok(())
    }

    /// Show what a page asks. One that is not on screen is told no: its question would be about nothing the user sees.
    #[cfg(target_os = "macos")]
    fn page_asks(&mut self, name: &str, q: &mac::ask::Question) {
        if self.active.as_deref() != Some(name) || !self.may_use() {
            return mac::ask::reply(q.number, None, false);
        }
        let text = userscripts::js_string;
        let _ = self.ui.focus();
        let _ = self.ui.evaluate_script(&format!("asks({},{},{},{},{},{},{})", q.number, text(name), text(q.kind), text(&q.host), text(&q.text), text(&q.preset), q.again));
    }

    /// Say in the sidebar how a download of `name` stands.
    #[cfg(target_os = "macos")]
    fn download_news(&mut self, name: &str, news: mac::downloads::News) -> Res {
        use mac::downloads::News;
        let (text, what) = match news {
            News::Started(file) => (format!("Downloading {file}"), "stop"),
            News::Saved(path) => {
                let text = format!("Saved {}", path.file_name().unwrap_or_default().to_string_lossy());
                self.saved = Some(path);
                (text, "show")
            }
            News::Failed(file, why) => (format!("{file} was not saved: {why}"), ""),
        };
        Ok(self.ui.evaluate_script(&format!("download({},{},{})", userscripts::js_string(name), userscripts::js_string(&text), userscripts::js_string(what)))?)
    }

    /// Push current state to the sidebar. Rust's `{:?}` string escaping is valid JS string
    /// syntax, and a `Vec`'s is a valid JS array. Uses the cached RAM numbers: no measuring here.
    fn sync(&self, error: &str) {
        let live: Vec<&String> = self.live.keys().collect();
        let url = self.active.as_ref().and_then(|name| self.live.get(name)?.address()).unwrap_or_default();
        let pinned: Vec<&String> = self.pinned.iter().collect();
        let lite: Vec<&String> = self.lite.iter().collect();
        let loading: Vec<&String> = self.loading().chain(self.sharing.placed_now()).collect();
        // The page each awake profile is on, for the sidebar's second line and the find box.
        let sites: Vec<String> = self
            .live
            .iter()
            .filter_map(|(name, p)| Some(format!("{name:?}:{:?}", p.address()?)))
            .collect();
        // Profiles with a proxy and where it points, for the row's "proxy" mark and its tooltip.
        let proxied: Vec<String> = self.net.iter().map(|(name, net)| format!("{name:?}:{:?}", self.net_label(name, net))).collect();
        let extra = format!(
            "{{pinned:{pinned:?},lite:{lite:?},loading:{loading:?},ads:{{{}}},sites:{{{}}},account:{},prev:{:?},wispMB:{},freeMB:{},floorMB:{},pressure:{},proxied:{{{}}},data:{},star:{:?},{},{}}}",
            self.ads(),
            sites.join(","),
            self.account_state(),
            self.previous.as_deref().unwrap_or(""),
            self.wisp_kb / 1024,
            self.free_kb / 1024,
            self.floor_mb,
            self.pressure,
            proxied.join(","),
            self.data_json(),
            self.star(),
            self.press_extra(),
            self.hub_extra()
        );
        // The questions of a page that is no longer on screen are over; the sidebar hides them by itself.
        #[cfg(target_os = "macos")]
        mac::ask::refuse(|name| self.active.as_deref() != Some(name));
        let note = self.net_note();
        let error = if error.is_empty() { &note } else { error };
        let js = format!(
            "render({:?},{live:?},{:?},{url:?},{},{extra});fail({error:?})",
            self.names(),
            self.active.as_deref().unwrap_or(""),
            self.max_live
        );
        let _ = self.ui.evaluate_script(&js);

        let title = self.active.as_ref().map_or_else(|| "wisp".to_string(), |name| format!("{name} – wisp"));
        if *self.title.borrow() != title {
            self.host.window.set_title(&title);
            *self.title.borrow_mut() = title;
        }
        if self.wide.get() != self.active.is_none() {
            self.wide.set(self.active.is_none());
            self.layout();
        }
    }

    /// One event from a page, the sidebar or a background thread, then the sidebar is told what is new.
    fn handle(&mut self, msg: Msg) {
        let done = match msg {
            Msg::Ui(msg) => self.on_ui(&msg),
            Msg::Page(asker, word) => match self.page_said(&asker, &word) {
                Ok(false) => return,
                done => done.map(drop),
            },
            #[cfg(target_os = "macos")]
            Msg::Quit => return self.dock_quit(),
            #[cfg(target_os = "macos")]
            Msg::Menu(word) => match self.menu(word) {
                Ok(false) => return,
                done => done.map(drop),
            },
            Msg::There(name) => {
                if let Some(p) = self.live.get_mut(&name) {
                    p.asked = None;
                    // The lists for the site that is there now, before it asks for what is on it.
                    #[cfg(target_os = "macos")]
                    if let Some(url) = p.page() {
                        adblock::apply(&p.view, Self::blocks_ads(&self.root.join(&name), &url));
                    }
                }
                self.press_page(&name, true);
                Ok(())
            }
            Msg::Arrived(name, url) => match self.arrived(&name, &url) {
                Ok(()) => return,
                failed => failed,
            },
            Msg::Loaded(name) => self.loaded(&name),
            Msg::Titled(name, title) => {
                if !self.titled(&name, &title) {
                    return;
                }
                Ok(())
            }
            #[cfg(target_os = "macos")]
            Msg::Ask(name, question) => {
                self.page_asks(&name, &question);
                return;
            }
            #[cfg(target_os = "macos")]
            Msg::Download(name, news) => {
                if let Some(p) = self.live.get_mut(&name) {
                    p.loading = None; // it is no page
                }
                self.download_news(&name, news)
            }
            Msg::Died(name, reason) => {
                let reason = why_ended(reason); // before its webview goes
                self.close(&name); // back to asleep; its address is kept, a click wakes it
                Err(format!("{name} stopped ({reason}) and was put to sleep. Click it to wake it.").into())
            }
            Msg::NetTest(id, result) => return self.net_result(&id, &result),
            Msg::Install(profile, url) => self.hub_install_link(&profile, &url),
            #[cfg(any(windows, target_os = "macos"))]
            Msg::File(profile, number, answer) => self.hub_file(&profile, number, answer),
            Msg::Read(profile, kind, raw) => self.hub_read(&profile, kind, &raw),
            Msg::Offer(url, profile, route) => {
                if self.may_use() {
                    self.share_offer_through(&url, Some(&profile), route);
                }
                return;
            }
            Msg::PorterAt(id, url) => self.porter_at(id, &url),
            Msg::PorterSaid(id, raw) => self.porter_said(id, &raw),
            #[cfg(target_os = "macos")]
            Msg::PorterSites(id, sites) => self.sites_found(id, sites),
            Msg::Share(id, answer) => self.share_answer(id, answer),
            Msg::Account(turn, work) => match self.account_work(turn, work) {
                Ok(false) => return,
                done => done.map(drop),
            },
            #[cfg(any(windows, target_os = "macos"))]
            Msg::Dns(url, tried) => self.dns_tried(url, tried),
            #[cfg(target_os = "macos")]
            Msg::Exit(name, proxy, found) => self.exit_found(&name, &proxy, found),
            Msg::Update(version) => {
                self.hub_update_found(version);
                Ok(())
            }
        };
        self.sync(&done.err().map(|e| e.to_string()).unwrap_or_default());
    }

    /// What is due by the clock. Every 10 s, and when a background load times out: measure RAM, let
    /// the pool put profiles to sleep or wake queued ones, and update the sidebar's gauge. Then the
    /// deadlines of scripts being read and profiles being shared. Only from an event that `may_work`.
    fn tick(&mut self) {
        let now = Instant::now();
        let mut done = Vec::new();
        self.data_tick();
        if now >= self.due() {
            self.sharing.slim(now);
            done.push(self.refresh());
        }
        if self.hub.fetch_due().is_some_and(|t| now >= t) {
            done.push(self.hub_tick());
        }
        if self.sharing.due().is_some_and(|t| now >= t) {
            done.push(self.share_step());
        }
        if now >= self.account_due() {
            done.extend(self.account_tick());
        }
        for done in done {
            self.sync(&done.err().map(|e| e.to_string()).unwrap_or_default());
        }
    }

    /// When `tick` must run next.
    fn next_tick(&self) -> Instant {
        #[cfg(target_os = "macos")]
        let data = (!self.relayed.is_empty()).then_some(self.data_at);
        #[cfg(not(target_os = "macos"))]
        let data = None;
        [self.hub.fetch_due(), self.sharing.due(), Some(self.account_due()), data].into_iter().flatten().fold(self.due(), Instant::min)
    }

    fn layout(&self) {
        let wide = self.wide.get();
        let (side, content) = self.host.rects(wide);
        let _ = self.ui.set_bounds(side);
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            use wry::WebViewExtUnix;
            let widget = self.ui.webview();
            widget.set_size_request(if wide { -1 } else { SIDEBAR as i32 }, -1);
            self.host.hbox.set_child_packing(&widget, wide, wide, 0, gtk::PackType::Start);
        }
        for p in self.live.values() {
            #[cfg(target_os = "macos")]
            if let Some(pane) = &p.pane {
                pane.place(content);
                continue; // the page and its console share it between them
            }
            let _ = p.view.set_bounds(content);
        }
    }
}

/// Whether the system says memory is short. Only macOS is asked: it keeps free RAM looking
/// plentiful by swapping (see `mac::mem::under_pressure`).
fn short_of_memory() -> bool {
    #[cfg(target_os = "macos")]
    return mem::under_pressure();
    #[cfg(not(target_os = "macos"))]
    false
}

/// A web process's end as wisp reports it. macOS's WebKit calls it a crash also when it ended the
/// process itself to stay under its limit, so that is told apart by how many are running.
fn why_ended(reason: String) -> String {
    #[cfg(target_os = "macos")]
    {
        let running = mem::tree_pss_by_name().get("com.apple.WebKit.WebContent").map_or(0, |p| p.0 as usize);
        if pool::at_process_limit(running) {
            return "WebKit's limit of about 400 web processes".to_string();
        }
    }
    reason
}

/// The bench stops opening profiles once free RAM drops under this, or the system says memory is
/// short, so a max-load run cannot push the machine into swap. macOS counts free RAM as free +
/// inactive + purgeable and a 16 GB Mac often shows under 5 GB of that, so there it matches the
/// pool's default floor.
#[cfg(target_os = "macos")]
const BENCH_FLOOR_KB: u64 = 2 * 1024 * 1024;
#[cfg(not(target_os = "macos"))]
const BENCH_FLOOR_KB: u64 = 5 * 1024 * 1024;
/// How long the loaded profiles run before RAM and CPU are read.
const BENCH_SETTLE: Duration = Duration::from_secs(15);
/// Read-only question put to each page at the end of a bench run.
const VIDEO_PROBE: &str =
    "(()=>{const v=document.querySelector('video');return !v?'none':v.paused?'paused':v.readyState>2?'playing':'loading'})()";

fn dir_size(path: &Path) -> u64 {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => dir_size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

/// `--bench <url> <count>`: open up to `count` fresh profiles on `url` one after another, let
/// them run, then report RAM, CPU, video state and disk use. Stops early at the RAM floor.
struct Bench {
    url: String,
    count: usize,
    baseline_kb: u64,
    available_kb: u64,
    /// None until the sidebar is up; then the time by which the current step gives up waiting.
    deadline: Option<Instant>,
    /// All profiles are open; no more will be.
    settling: bool,
    settled_at: Instant,
    cpu_ticks_at_settle: u64,
    probed: bool,
    /// Answers to `VIDEO_PROBE`, counted per answer.
    video: Arc<Mutex<BTreeMap<String, u32>>>,
    stopped_early: Option<String>,
    /// Web processes that ended during the run: "profile: reason".
    died: Vec<String>,
}

impl Bench {
    fn new(url: &str, count: usize) -> Self {
        Self {
            url: url.to_string(),
            count,
            baseline_kb: 0,
            available_kb: 0,
            deadline: None,
            settling: false,
            settled_at: Instant::now(),
            cpu_ticks_at_settle: 0,
            probed: false,
            video: Default::default(),
            stopped_early: None,
            died: Vec::new(),
        }
    }

    fn last_opened(app: &App) -> String {
        format!("bench-{:04}", app.live.len().saturating_sub(1))
    }

    /// Advance one step. Returns true when the report has been printed.
    fn step(&mut self, app: &mut App) -> bool {
        if self.settling && self.probed {
            self.report(app);
            return true;
        }
        if self.settling {
            self.probed = true; // answers arrive on the main loop within the next few seconds
            for profile in app.live.values() {
                let tally = self.video.clone();
                let _ = profile.view.evaluate_script_with_callback(VIDEO_PROBE, move |answer| {
                    *tally.lock().unwrap().entry(answer.trim_matches('"').to_string()).or_default() += 1;
                });
            }
            self.deadline = Some(Instant::now() + Duration::from_secs(3));
            return false;
        }
        if self.deadline.is_none() {
            self.baseline_kb = mem::tree_pss_kb();
            self.available_kb = mem::available_kb();
        }
        let opened = app.live.len();
        let free_kb = mem::available_kb();
        let limits = pool::Limits {
            max_live: 0,
            floor_kb: BENCH_FLOOR_KB,
            free_kb,
            avg_kb: 0,
            pressure: short_of_memory(),
            eased: false,
        };
        if opened > 0 && opened < self.count && !pool::can_wake(&limits, opened) {
            self.stopped_early = Some(if limits.pressure {
                format!("the system reports memory pressure ({} MB still counted as free)", free_kb / 1024)
            } else {
                format!("free RAM fell to {} MB (floor is {} MB)", free_kb / 1024, BENCH_FLOOR_KB / 1024)
            });
            self.count = opened;
        }
        if opened < self.count {
            if let Err(e) = app.open(&format!("bench-{opened:04}"), Some(&self.url)) {
                self.stopped_early = Some(format!("profile {opened} failed to open: {e}"));
                self.count = opened; // report on what did open
            }
            self.deadline = Some(Instant::now() + Duration::from_secs(30));
        } else {
            self.settling = true;
            self.settled_at = Instant::now();
            self.cpu_ticks_at_settle = mem::tree_cpu_ticks();
            self.deadline = Some(Instant::now() + BENCH_SETTLE);
        }
        false
    }

    fn report(&self, app: &App) {
        let opened = app.live.len();
        let total = mem::tree_pss_kb();
        let per = total.saturating_sub(self.baseline_kb) / opened.max(1) as u64;
        println!("url                 {}", self.url);
        println!("profiles live       {opened}");
        if let Some(why) = &self.stopped_early {
            println!("stopped early       {why}");
        }
        println!("baseline            {} MB  (shell + sidebar)", self.baseline_kb / 1024);
        println!("total               {} MB", total / 1024);
        println!("per profile         {} MB", per / 1024);
        println!("memory measure      {}", mem::METRIC);
        for (name, (procs, kb)) in mem::tree_pss_by_name() {
            println!("  {:>5} MB  {procs:>3} x {name}", kb / 1024);
        }
        if per == 0 {
            println!("RAM and CPU measurement is not available on this OS yet");
            return;
        }
        println!(
            "fits in free RAM    ~{}  ({} MB was available at start)",
            self.available_kb / per,
            self.available_kb / 1024
        );
        // ponytail: assumes the usual 100 clock ticks per second; read sysconf if that ever differs.
        let ticks = mem::tree_cpu_ticks().saturating_sub(self.cpu_ticks_at_settle);
        let cores = ticks as f64 / 100.0 / self.settled_at.elapsed().as_secs_f64();
        println!("cpu                 {cores:.1} cores busy with all of them loaded");
        let video = self.video.lock().unwrap();
        if video.keys().any(|state| state != "none") {
            let states: Vec<String> = video.iter().map(|(state, n)| format!("{n} {state}")).collect();
            println!("video               {}", states.join(", "));
        }
        if !self.died.is_empty() {
            println!("web process ended   {} ({})", self.died.len(), self.died.join("; "));
        }
        println!("disk per profile    {} MB", dir_size(&app.root) / opened.max(1) as u64 / 1024 / 1024);
    }
}

#[cfg(target_os = "linux")]
mod mem {
    use std::{
        collections::{BTreeMap, HashMap},
        fs,
    };

    pub const METRIC: &str = "PSS (proportional set size)";

    fn field_kb(text: &str, key: &str) -> u64 {
        text.lines()
            .filter(|l| l.starts_with(key))
            .filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            .sum()
    }

    /// Fields of `/proc/<pid>/stat` after the name: "pid (comm) state ppid ...". The name may
    /// contain spaces, so split after the last ')'. Index 0 is `state`.
    fn stat_fields(pid: u32) -> Option<Vec<String>> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        Some(stat.rsplit_once(") ")?.1.split_whitespace().map(String::from).collect())
    }

    /// This process and every descendant: the engine's web and network processes.
    fn tree() -> Vec<u32> {
        let mut parent = HashMap::new();
        for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            let ppid = stat_fields(pid).and_then(|f| f.get(1)?.parse::<u32>().ok());
            parent.insert(pid, ppid.unwrap_or(0));
        }
        let me = std::process::id();
        let mine = |mut pid: u32| {
            while pid > 1 {
                if pid == me {
                    return true;
                }
                pid = parent.get(&pid).copied().unwrap_or(0);
            }
            false
        };
        parent.keys().copied().filter(|&pid| mine(pid)).collect()
    }

    /// Proportional RAM of the whole tree, grouped by process name. PSS counts shared pages
    /// once, so the sum is honest.
    pub fn tree_pss_by_name() -> BTreeMap<String, (u32, u64)> {
        let mut by_name = BTreeMap::new();
        for pid in tree() {
            let Ok(rollup) = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) else { continue };
            let name = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            let slot: &mut (u32, u64) = by_name.entry(name.trim().to_string()).or_default();
            slot.0 += 1;
            slot.1 += field_kb(&rollup, "Pss:");
        }
        by_name
    }

    pub fn tree_pss_kb() -> u64 {
        tree_pss_by_name().values().map(|v| v.1).sum()
    }

    /// CPU time the whole tree has used so far, in clock ticks (user + system).
    pub fn tree_cpu_ticks() -> u64 {
        let ticks = |pid| {
            let fields = stat_fields(pid)?;
            Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
        };
        tree().into_iter().filter_map(ticks).sum()
    }

    pub fn available_kb() -> u64 {
        fs::read_to_string("/proc/meminfo").map(|t| field_kb(&t, "MemAvailable:")).unwrap_or(0)
    }
}

/// Ad and tracker blocking with WebKit's own content filter: the engine drops requests to the
/// listed hosts before they are made, so blocked content costs no RAM or CPU.
/// The Rust bindings do not wrap this API, hence the raw calls.
#[cfg(target_os = "linux")]
mod adblock {
    use gtk::gio::ffi::GAsyncResult;
    use gtk::glib::{self, ffi::gpointer, gobject_ffi::GObject, object::ObjectType, translate::ToGlibPtr};
    use crate::rules::{lite_rules_json, rules_json};
    use std::{cell::Cell, ffi::CString, path::Path, ptr};
    use webkit2gtk_sys as wk;

    type Filter = *mut wk::WebKitUserContentFilter;

    thread_local! {
        /// Null until WebKit has compiled each list, a few ms after start. A profile opened
        /// before that runs without it until it is next loaded.
        static HOSTS: Cell<Filter> = const { Cell::new(ptr::null_mut()) };
        /// Lite mode's list (see `set_lite`).
        static LITE: Cell<Filter> = const { Cell::new(ptr::null_mut()) };
    }

    pub fn init(store_dir: &Path) {
        let _ = std::fs::create_dir_all(store_dir);
        let Ok(dir) = CString::new(store_dir.to_string_lossy().as_bytes()) else { return };
        // SAFETY: all pointers are valid for the calls; WebKit copies the path and identifiers
        // and takes its own reference on the bytes. The store is deliberately never freed (it
        // lives as long as the app).
        unsafe {
            let store = wk::webkit_user_content_filter_store_new(dir.as_ptr());
            for (id, json, done) in [
                (c"wisp-hosts", rules_json(), saved_hosts as Saved),
                (c"wisp-lite", lite_rules_json(), saved_lite as Saved),
            ] {
                let json = glib::Bytes::from_owned(json.into_bytes());
                wk::webkit_user_content_filter_store_save(store, id.as_ptr(), json.to_glib_none().0, ptr::null_mut(), Some(done), ptr::null_mut());
            }
        }
    }

    type Saved = unsafe extern "C" fn(*mut GObject, *mut GAsyncResult, gpointer);

    unsafe extern "C" fn saved_hosts(store: *mut GObject, result: *mut GAsyncResult, _: gpointer) {
        // SAFETY: GLib calls this on the main thread with the store and result of its save.
        unsafe { keep(store, result, &HOSTS, "ad blocking is off") }
    }

    unsafe extern "C" fn saved_lite(store: *mut GObject, result: *mut GAsyncResult, _: gpointer) {
        // SAFETY: as `saved_hosts`.
        unsafe { keep(store, result, &LITE, "lite mode is off") }
    }

    /// Finish a save and keep the compiled filter (an owned reference, for the life of the app).
    unsafe fn keep(store: *mut GObject, result: *mut GAsyncResult, slot: &'static std::thread::LocalKey<Cell<Filter>>, off: &str) {
        let mut error = ptr::null_mut();
        // SAFETY: the store and result come straight from GLib's callback for this save.
        let filter = unsafe { wk::webkit_user_content_filter_store_save_finish(store.cast(), result, &mut error) };
        if filter.is_null() {
            eprintln!("{off}: the rule list did not compile");
            if !error.is_null() {
                // SAFETY: a non-null GError out-param is owned by the caller.
                unsafe { glib::ffi::g_error_free(error) };
            }
            return;
        }
        slot.with(|f| f.set(filter));
    }

    /// Add or remove one of the compiled lists on a page. Nothing happens before it compiled.
    fn switch(view: &wry::WebView, list: &'static std::thread::LocalKey<Cell<Filter>>, on: bool) {
        use wry::WebViewExtUnix;
        let filter = list.with(Cell::get);
        if filter.is_null() {
            return;
        }
        let webview = view.webview();
        // SAFETY: `webview` is alive for both calls; the manager belongs to it and takes (or
        // drops) its own reference on the filter.
        unsafe {
            let manager = wk::webkit_web_view_get_user_content_manager(webview.as_ptr());
            if on {
                wk::webkit_user_content_manager_add_filter(manager, filter);
            } else {
                wk::webkit_user_content_manager_remove_filter(manager, filter);
            }
        }
    }

    pub fn apply(view: &wry::WebView) {
        switch(view, &HOSTS, true);
    }

    /// Lite mode for this page: images, media, fonts and other sites' scripts are blocked. The
    /// page reloads, so what it already loaded goes too (or comes back).
    pub fn set_lite(view: &wry::WebView, on: bool) {
        switch(view, &LITE, on);
    }
}

/// Other systems: no RAM numbers, so the pool goes by the profile limit only.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod mem {
    pub const METRIC: &str = "none";
    pub fn tree_pss_by_name() -> std::collections::BTreeMap<String, (u32, u64)> {
        Default::default()
    }
    pub fn tree_pss_kb() -> u64 {
        0
    }
    pub fn tree_cpu_ticks() -> u64 {
        0
    }
    pub fn available_kb() -> u64 {
        0
    }
}

fn main() -> Res {
    // NVIDIA's EGL library crashes WebKit's GStreamer GL video sink (SIGFPE in libnvidia-eglcore),
    // which kills the page the moment a visible video starts. Without the GL sink video still
    // plays, at some CPU cost. Other GPUs keep the fast path.
    #[cfg(target_os = "linux")]
    if Path::new("/proc/driver/nvidia").exists() && std::env::var_os("WEBKIT_GST_DISABLE_GL_SINK").is_none() {
        // SAFETY: first statement of main, no other thread exists yet.
        unsafe { std::env::set_var("WEBKIT_GST_DISABLE_GL_SINK", "1") };
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut bench = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => None,
        ["--bench", url, count] => Some(Bench::new(url, count.parse().map_err(|_| "count must be a number")?)),
        // Runs here rather than under `cargo test`: AppKit needs the main thread, which libtest
        // never gives a test.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        ["--selftest"] | ["--selftest", "leaks" | "look"] => {
            if let Err(failed) = selftest::run(args.get(1).map_or("", String::as_str)) {
                println!("FAIL {failed}");
                std::process::exit(1);
            }
            return Ok(());
        }
        #[cfg(any(windows, target_os = "macos"))]
        ["--apptest"] | ["--apptest", "second-lock" | "proxies" | "proxy-change" | "share-route" | "accounts" | "upgrade" | "library" | "scripts" | "downloads" | "outside" | "asks" | "press" | "parity" | "console" | "pages" | "screens" | "iphone" | "stress" | "identity"] => {
            if let Err(failed) = apptest::run(args.get(1).map_or("", String::as_str)) {
                println!("FAIL {failed}");
                std::process::exit(1);
            }
            return Ok(());
        }
        // The second wisp of the leak checks' restart.
        #[cfg(target_os = "macos")]
        ["--selftest", "leaks-child", root] => {
            if let Err(failed) = selftest::leaks::child(Path::new(root)) {
                println!("FAIL {failed}");
                std::process::exit(1);
            }
            return Ok(());
        }
        // The wisp that the stress test kills.
        #[cfg(any(windows, target_os = "macos"))]
        ["--apptest", "stress-kill", root, round] => {
            if let Err(failed) = apptest::stress::child(Path::new(root), round.parse()?) {
                println!("FAIL {failed}");
                std::process::exit(1);
            }
            return Ok(());
        }
        _ => return Err("usage: wisp [--bench <url> <count> | --selftest]".into()),
    };
    // Bench profiles are throwaway: keep them out of the real profile folder.
    let root = match bench {
        Some(_) => std::env::temp_dir().join(format!("wisp-bench-{}", std::process::id())),
        // A debug build can be tried by hand in a folder of its own. Being outside wisp's own, it
        // has the test Keychain entry too (`network::secret::service`) and no account server.
        None => match std::env::var_os("WISP_DATA").filter(|_| cfg!(debug_assertions)).map(PathBuf::from) {
            Some(dir) if dir.is_absolute() && !dir.starts_with(data_root()) => dir,
            Some(_) => return Err("WISP_DATA must be a full path outside wisp's own folder".into()),
            None => data_root(),
        },
    };

    let event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    #[cfg(target_os = "macos")]
    mac::menu::install(event_loop.create_proxy());
    #[cfg(target_os = "macos")]
    if bench.is_none() {
        mac::quit::install(event_loop.create_proxy());
    }
    let builder = WindowBuilder::new().with_title("wisp").with_inner_size(LogicalSize::new(1280, 800));
    #[cfg(target_os = "macos")]
    let builder = mac::window::configure(builder);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_window_icon(window_icon());
    let window = builder.build(&event_loop)?;
    #[cfg(not(target_os = "macos"))]
    paint_ground(&window, window.theme());
    #[cfg(target_os = "macos")]
    mac::window::after_build(&window);
    let mut app = App::new(Host::new(window), event_loop.create_proxy(), root.clone())?;
    if bench.is_some() {
        // The bench measures all of them loaded at once: no cap and no RAM floor.
        app.max_live = 0;
        app.floor_mb = 0;
        app.bench = true;
        app.account.free = true;
        stores::track();
        stores::catch_stop();
    } else if app.may_use()
        && let Err(e) = app.restore()
    {
        eprintln!("wisp: could not wake every profile from last time: {e}");
    }

    if bench.is_none() {
        scripthub::spawn_update_checks(event_loop.create_proxy(), app.hub.check_updates.clone());
    }
    // Bench: set once the run is over; from then on the loop only turns to remove its data stores.
    let mut removal: Option<stores::Removal> = None;
    // The Dock's Quit has been answered: AppKit ends wisp in a moment.
    #[cfg(target_os = "macos")]
    let mut answered = false;
    event_loop.run(move |event, _, flow| {
        #[cfg(target_os = "macos")]
        if answered {
            return;
        }
        if let Some(r) = removal.as_mut() {
            if r.done() {
                let _ = fs::remove_dir_all(&root);
                *flow = if stores::stop_asked() { ControlFlow::ExitWithCode(130) } else { ControlFlow::Exit };
            } else {
                *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(100));
            }
            return;
        }
        let mut done = false;
        let working = may_work(&event);
        match event {
            Event::UserEvent(msg) => match (bench.as_mut(), msg) {
                (Some(b), Msg::Died(name, reason)) => b.died.push(format!("{name}: {}", why_ended(reason))),
                (b, msg) => {
                    let (ui, loaded) = (matches!(msg, Msg::Ui(_)), if let Msg::Loaded(name) = &msg { Some(name.clone()) } else { None });
                    app.handle(msg);
                    if let Some(b) = b {
                        let sidebar_up = ui && b.deadline.is_none(); // start the run
                        if sidebar_up || loaded.is_some_and(|name| !b.settling && name == Bench::last_opened(&app)) {
                            done = b.step(&mut app);
                        }
                    }
                }
            },
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => app.layout(),
            // wisp comes to the front: has another device taken the account meanwhile?
            Event::WindowEvent { event: WindowEvent::Focused(true), .. } => app.sync_look(),
            #[cfg(not(target_os = "macos"))]
            Event::WindowEvent { event: WindowEvent::ThemeChanged(theme), .. } => paint_ground(&app.host.window, theme),
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                #[cfg(target_os = "macos")]
                if bench.is_none() && !app.may_close() {
                    return;
                }
                if bench.is_none() {
                    app.save_awake(); // which profiles to wake next start
                    if app.account_quit() {
                        app.close_all(); // and each profile's address
                        *flow = ControlFlow::Exit;
                    }
                } else {
                    done = true; // the bench still has to clean up
                }
            }
            _ => {}
        }
        if app.account.quit_now(app.sharing.moves()) {
            #[cfg(target_os = "macos")]
            mac::quit::keep_stores(app.live.values().map(|p| &p.view));
            app.close_all();
            #[cfg(target_os = "macos")]
            if app.by_dock {
                mac::quit::allow();
                answered = true;
                *flow = ControlFlow::Wait;
                return;
            }
            *flow = ControlFlow::Exit;
        }
        if *flow == ControlFlow::Exit {
            return;
        }
        if working {
            app.tick();
        }
        let mut until = app.next_tick();
        if let Some(b) = bench.as_mut() {
            let stopped = stores::stop_asked();
            if working && !done && !stopped && b.deadline.is_some_and(|d| Instant::now() >= d) {
                done = b.step(&mut app); // page never reported "finished": move on anyway
            }
            if done || stopped {
                app.live.clear(); // WebKit keeps a data store that a webview still holds
                removal = Some(stores::Removal::new());
                *flow = ControlFlow::WaitUntil(Instant::now());
                return;
            }
            if let Some(d) = b.deadline {
                until = until.min(d);
            }
            until = until.min(Instant::now() + Duration::from_millis(250)); // to notice Ctrl+C
        }
        *flow = ControlFlow::WaitUntil(until);
    });
}

/// Whether the app may do its work on this event. Opening a web view, and reading its cookies, runs
/// Windows' message loop until WebView2 answers. While tao closes a round of events (these three) its
/// own next round can start inside that loop, and it panics: "event handler is re-entrant".
fn may_work(event: &Event<Msg>) -> bool {
    !matches!(event, Event::MainEventsCleared | Event::RedrawRequested(_) | Event::RedrawEventsCleared)
}

#[cfg(test)]
mod tests {
    use super::valid_name;

    #[test]
    fn what_is_swept_after_a_rename_is_not_the_profile_under_its_new_case() {
        let root = std::env::temp_dir().join(format!("wisp-ghost-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Work")).unwrap();
        std::fs::write(root.join("Work/cookies"), "signed in").unwrap();
        super::App::sweep_ghost(&root, "work");
        let stays = root.join("Work/cookies").is_file();
        super::App::sweep_ghost(&root, "Work");
        let gone = !root.join("Work").exists();
        let _ = std::fs::remove_dir_all(&root);
        assert!(stays && gone);
    }

    #[test]
    fn profile_names_cannot_escape_the_profile_folder() {
        for ok in ["work", "a-b_2", "X"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", "..", "a/b", "a\\b", "a b", "a:b", "é", &"x".repeat(65)] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn an_address_entered_while_a_profile_wakes_is_asked_for_again_only_if_it_was_dropped() {
        use super::woke_elsewhere as dropped;
        let first = "https://mail.example.com/inbox";
        assert!(dropped(first, first, "https://shop.example.org/"));
        assert!(dropped("https://mail.example.com/login", first, "https://shop.example.org/"), "where it woke sent it on");
        assert!(dropped(first, first, "https://mail.example.com/sent"), "same site, other page");
        assert!(!dropped("https://shop.example.org/", first, "https://shop.example.org/"));
        assert!(!dropped("https://www.shop.example.org/en", first, "https://shop.example.org/"), "the site sent it on");
        assert!(!dropped("https://pay.example.net/", first, "https://shop.example.org/"), "another site: not where it woke");
        assert!(!dropped(first, first, first));
    }

    #[test]
    fn inside_at_depth_refuses_shallow_paths_siblings_and_climbing_out() {
        use super::inside_at_depth as inside;
        use std::path::Path;
        let dir = Path::new("/p/.webview2");
        assert!(inside(dir, Path::new("/p/.webview2/EBWebView/ab12"), 2));
        assert!(inside(dir, Path::new("/p/.webview2/EBWebView"), 1));
        assert!(!inside(dir, Path::new("/p/.webview2/EBWebView"), 2), "every profile lives there");
        assert!(inside(dir, Path::new("/p/.webview2/x"), 0) && !inside(dir, dir, 0), "depth 0 still means inside");
        for bad in ["/p/.webview2", "/p/.webview2/", "/p", "/p/.webview2x/a/b", "/p/.webview2/a/../b/c", "/p/.webview2/../a/b", "", "a"] {
            assert!(!inside(dir, Path::new(bad), 2), "{bad}");
        }
    }

    #[test]
    fn old_site_data_goes_and_what_wisp_keeps_of_a_profile_stays() {
        let dir = std::env::temp_dir().join(format!("wisp-sitedata-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("localstorage")).unwrap();
        for file in ["cookies", "localstorage/a", "network", "proxy_lock", "account_record", "last_url"] {
            std::fs::write(dir.join(file), "x").unwrap();
        }
        super::drop_site_data(&dir).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["account_record", "last_url", "network", "proxy_lock"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sidebar_shows_no_page_but_its_own() {
        use super::own_page;
        // How the engines name a page given as text.
        assert!(own_page("about:blank", true) && own_page("data:text/html;charset=utf-8;base64,PGh0bWw+", true) && own_page("about:blank", false));
        for url in ["https://evil.example/", "HTTP://evil.example/", "file:///C:/evil.html", "blob:https://evil.example/1", "data:text/html,evil"] {
            assert!(!own_page(url, false), "{url}");
        }
        assert!(!own_page("https://evil.example/", true));
    }

    /// Something else can have a file for a moment, or this app too many open.
    #[cfg(any(unix, windows))]
    #[test]
    fn what_cannot_be_read_now_is_not_replaced() {
        use crate::{sync::Files, userscripts::Library};
        use std::fs;
        // Until what this gives is dropped, `file` cannot be read, and can still be replaced.
        #[cfg(unix)]
        fn hold(file: &std::path::Path) -> impl Drop {
            use std::os::unix::fs::PermissionsExt;
            struct Held(std::path::PathBuf);
            impl Drop for Held {
                fn drop(&mut self) {
                    let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o600)); // gone: it was replaced
                }
            }
            fs::set_permissions(file, fs::Permissions::from_mode(0o200)).unwrap();
            Held(file.to_path_buf())
        }
        // Windows: another program has it open and lets others delete or rename it, nothing more.
        #[cfg(windows)]
        fn hold(file: &std::path::Path) -> impl Drop {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_DELETE: u32 = 4;
            struct Held(#[allow(dead_code)] fs::File);
            impl Drop for Held {
                fn drop(&mut self) {}
            }
            let held = Held(fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_DELETE).open(file).unwrap());
            assert!(fs::read(file).is_err(), "the file can still be read");
            held
        }
        let root = std::env::temp_dir().join(format!("wisp-unread-{}", std::process::id()));
        let dir = root.join("work");
        fs::create_dir_all(&dir).unwrap();
        let mut wrong = Vec::new();
        let mut kept = |what: &'static str, file: std::path::PathBuf, change: &mut dyn FnMut() -> bool| {
            let before = fs::read(&file).unwrap();
            let held = hold(&file);
            let done = change();
            drop(held);
            if done || fs::read(&file).unwrap() != before {
                wrong.push(what);
            }
        };
        super::store_id(&dir).unwrap();
        kept("the logins", dir.join("store_id"), &mut || super::store_id(&dir).is_ok());
        let _ = crate::fingerprint::seed(&dir);
        kept("the look", dir.join("fp_seed"), &mut || {
            let _ = crate::fingerprint::seed(&dir);
            false
        });

        let files = Files::new(&root);
        let page = |n: &str| (format!("https://{n}.example/"), n.to_string());
        files.set_bookmarks(&[page("a"), page("b")]).unwrap();
        kept("the bookmarks", root.join(".account/common/bookmarks"), &mut || {
            let mut all = files.bookmarks(None);
            all.push(page("c"));
            files.set_bookmarks(&all).is_ok()
        });

        let scripts = root.join(".scripts");
        let source = |name: &str| format!("// ==UserScript==\n// @name {name}\n// @match *://*/*\n// ==/UserScript==\n");
        let mut library = Library::open(&scripts);
        let first = library.install(&source("one"), "", "").unwrap();
        kept("the list of scripts", scripts.join("index"), &mut || Library::open(&scripts).install(&source("two"), "", "").is_ok());
        let file = scripts.join(format!("{first}.user.js"));
        let held = hold(&file);
        Library::open(&scripts).install(&source("three"), "", "").unwrap();
        drop(held);
        if Library::open(&scripts).get(&first).is_none() {
            wrong.push("a script");
        }

        files.note(Some("work"), "l").unwrap();
        let note = dir.join("account_changed");
        let held = hold(&note);
        if !files.item(Some("work".into())).logins {
            wrong.push("that a login changed");
        }
        drop(held);
        let _ = fs::remove_dir_all(&root);
        assert!(wrong.is_empty(), "lost: {wrong:?}");
    }

    #[test]
    fn store_id_is_kept_per_profile_and_survives_a_rename() {
        use super::store_id;
        let root = std::env::temp_dir().join(format!("wisp-store-id-{}", std::process::id()));
        let (a, b, renamed) = (root.join("a"), root.join("b"), root.join("renamed"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let id = store_id(&a).unwrap();
        assert_eq!(store_id(&a).unwrap(), id, "same profile, same store");
        assert_ne!(store_id(&b).unwrap(), id, "another profile, another store");
        std::fs::rename(&a, &renamed).unwrap();
        assert_eq!(store_id(&renamed).unwrap(), id, "rename keeps the store");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The real-window checks of `wisp --selftest`. GTK takes any thread, so libtest can host
    /// them on Linux; on macOS they run from `main()` only (see `selftest`).
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "opens a real window. Linux (needs a display): cargo test --release -- --ignored. \
                macOS cannot host it in libtest (AppKit needs the main thread): cargo run --release -- --selftest"]
    fn real_window_pool_restore_isolation_and_ad_block() {
        if let Err(failed) = super::selftest::run("") {
            panic!("FAIL {failed}");
        }
    }
}
