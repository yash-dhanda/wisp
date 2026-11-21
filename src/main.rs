#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! wisp: a small multi-profile browser shell. The system webview does the rendering;
//! this file owns the window, the profile list and the RAM benchmark.

use std::{
    collections::BTreeMap,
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
use wry::{
    PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder,
    dpi::{LogicalPosition, LogicalSize as WrySize},
};

const SIDEBAR: u32 = 264;
const HOME: &str = "https://duckduckgo.com";
/// How many profiles stay loaded at once unless the user changes it in the sidebar.
const DEFAULT_MAX_LIVE: usize = 30;

type Res<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod rules;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac::{adblock, mem, quiet};
mod pool;

/// Lite mode per profile (a second rule list). macOS only for now.
#[cfg(target_os = "macos")]
use mac::adblock::set_lite;
#[cfg(not(target_os = "macos"))]
fn set_lite(_: &WebView, _: bool) {}

/// Hidden profiles stop media; sleeping ones give back their disk cache. macOS only for now.
#[cfg(not(target_os = "macos"))]
mod quiet {
    pub fn hidden(_: &wry::WebView) {}
    pub fn shown(_: &wry::WebView) {}
    pub fn trim(_: &std::path::Path) {}
}

/// Logical px between the top of the window and the page view. On macOS the transparent title
/// bar sits over the top of the window; the sidebar runs under it, the page may not.
#[cfg(target_os = "macos")]
const CONTENT_TOP: u32 = mac::window::TITLEBAR;
#[cfg(not(target_os = "macos"))]
const CONTENT_TOP: u32 = 0;

enum Msg {
    /// Command from the sidebar page.
    Ui(String),
    /// A profile finished loading a page.
    Loaded(String),
    /// A profile's web process ended on its own: (profile, engine's reason).
    #[cfg_attr(windows, allow(dead_code))] // WebView2 hookup comes with the Windows work
    Died(String, String),
}

/// Profile names double as folder names, so this is the path-traversal guard.
fn valid_name(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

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

/// A profile's macOS data-store id: 16 random bytes made once and kept in its folder, so a
/// renamed profile keeps its logins.
#[cfg(any(target_os = "macos", test))]
fn store_id(dir: &Path) -> std::io::Result<[u8; 16]> {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let file = dir.join("store_id");
    if let Some(id) = fs::read(&file).ok().and_then(|bytes| <[u8; 16]>::try_from(bytes).ok()) {
        return Ok(id);
    }
    // Each RandomState carries fresh random keys: unique ids without a dependency. Not a secret.
    let random = || RandomState::new().build_hasher().finish().to_ne_bytes();
    let mut id = [0u8; 16];
    id[..8].copy_from_slice(&random());
    id[8..].copy_from_slice(&random());
    fs::write(&file, id)?;
    Ok(id)
}

/// The window plus whatever the platform needs to host several webviews in it.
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
    fn rects(&self) -> (Rect, Rect) {
        let size = self.window.inner_size().to_logical::<u32>(self.window.scale_factor());
        let rect = |x: u32, y: u32, w: u32| Rect {
            position: LogicalPosition::new(x, y).into(),
            size: WrySize::new(w, size.height.saturating_sub(y)).into(),
        };
        (rect(0, 0, SIDEBAR), rect(SIDEBAR, CONTENT_TOP, size.width.saturating_sub(SIDEBAR)))
    }
}

struct Profile {
    view: WebView, // declared first so it drops before its context
    _ctx: WebContext,
    /// Value of `App::tick` when this profile was last shown; lowest = first to be unloaded.
    used: u64,
}

struct App {
    host: Host,
    proxy: EventLoopProxy<Msg>,
    root: PathBuf,
    ui: WebView,
    live: BTreeMap<String, Profile>,
    active: Option<String>,
    /// Cap on loaded profiles. Past it, the least recently shown one is unloaded (data kept).
    max_live: usize,
    tick: u64,
    /// RAM bench run: media may autoplay (worst-case load) and every page is muted.
    bench: bool,
}

impl App {
    fn new(host: Host, proxy: EventLoopProxy<Msg>, root: PathBuf) -> Res<Self> {
        fs::create_dir_all(&root)?;
        adblock::init(&root.join(".filters"));
        let max_live = fs::read_to_string(root.join(".max_live"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(DEFAULT_MAX_LIVE);
        let ipc = proxy.clone();
        let html = include_str!("ui.html");
        // Lets the sidebar's stylesheet leave room for the traffic lights.
        #[cfg(target_os = "macos")]
        let html = html.replacen(r#"<html lang="en">"#, r#"<html lang="en" data-os="mac">"#, 1);
        let ui = host.attach(
            WebViewBuilder::new()
                .with_html(html)
                .with_bounds(host.rects().0)
                .with_ipc_handler(move |req| drop(ipc.send_event(Msg::Ui(req.into_body())))),
        )?;
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            use wry::WebViewExtUnix;
            let widget = ui.webview();
            widget.set_size_request(SIDEBAR as i32, -1);
            host.hbox.set_child_packing(&widget, false, false, 0, gtk::PackType::Start);
        }
        Ok(Self { host, proxy, root, ui, live: BTreeMap::new(), active: None, max_live, tick: 0, bench: false })
    }

    /// Every profile folder on disk, sorted.
    // ponytail: re-reads the folder and resends every name on each update. Fine for thousands
    // (measured: sidebar handles 20,000); cache the list if counts go far past that.
    fn names(&self) -> Vec<String> {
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

    /// Show `name`, loading it first if it is not live: at `url`, else where it was last, else
    /// the home page. Creates the profile if new.
    fn open(&mut self, name: &str, url: Option<&str>) -> Res {
        if !valid_name(name) {
            return Err("Names use letters, digits, - and _ only.".into());
        }
        if !self.live.contains_key(name) {
            let dir = self.root.join(name);
            fs::create_dir_all(&dir)?;
            let last = fs::read_to_string(dir.join("last_url")).unwrap_or_default();
            let url = url.unwrap_or(if last.starts_with("http") { last.trim() } else { HOME });
            // One data folder per profile = separate cookies, storage and cache.
            let mut ctx = WebContext::new(Some(dir.clone()));
            let (proxy, owner) = (self.proxy.clone(), name.to_string());
            let builder = WebViewBuilder::new_with_web_context(&mut ctx)
                .with_url(url)
                .with_autoplay(self.bench)
                .with_bounds(self.host.rects().1)
                .with_on_page_load_handler(move |event, _| {
                    if matches!(event, PageLoadEvent::Finished) {
                        let _ = proxy.send_event(Msg::Loaded(owner.clone()));
                    }
                });
            // macOS WebKit ignores the data folder, so isolation there comes from a data store
            // of the profile's own (needs macOS 14 or newer).
            #[cfg(target_os = "macos")]
            let builder = {
                use wry::WebViewBuilderExtDarwin;
                let (proxy, owner) = (self.proxy.clone(), name.to_string());
                let builder = builder
                    .with_back_forward_navigation_gestures(true)
                    .with_data_store_identifier(store_id(&dir)?)
                    .with_on_web_content_process_terminate_handler(move || {
                        drop(proxy.send_event(Msg::Died(owner.clone(), "crashed".to_string())))
                    });
                if self.bench { builder.with_initialization_script(mac::MUTE_MEDIA) } else { builder }
            };
            let view = self.host.attach(builder)?;
            adblock::apply(&view);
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
            #[cfg(target_os = "linux")]
            if self.bench {
                use gtk::glib::object::ObjectType;
                use wry::WebViewExtUnix;
                // SAFETY: the webview is alive; this only sets its muted flag.
                unsafe { webkit2gtk_sys::webkit_web_view_set_is_muted(view.webview().as_ptr(), 1) };
            }
            self.live.insert(name.to_string(), Profile { view, _ctx: ctx, used: 0 });
        }
        self.tick += 1;
        let tick = self.tick;
        for (n, p) in &mut self.live {
            p.view.set_visible(n == name)?;
            if n == name {
                p.used = tick;
            }
        }
        if self.active.as_deref() != Some(name) {
            if let Some(prev) = self.active_view() {
                quiet::hidden(prev);
            }
            if let Some(p) = self.live.get(name) {
                quiet::shown(&p.view);
            }
        }
        self.active = Some(name.to_string());
        self.evict();
        Ok(())
    }

    /// Unload a profile's page. Its data stays on disk, and so does the address it was on,
    /// so opening it again lands on the same page.
    fn close(&mut self, name: &str) {
        if let Some(p) = self.live.remove(name) {
            if let Ok(url) = p.view.url() {
                let _ = fs::write(self.root.join(name).join("last_url"), url);
            }
            drop(p); // the webview goes first, then its cache
            quiet::trim(&self.root.join(name));
        }
        if self.active.as_deref() == Some(name) {
            self.active = None;
        }
    }

    /// Put profiles to sleep as the pool decides (least recently shown first).
    fn evict(&mut self) {
        let awake: Vec<pool::Awake> =
            self.live.iter().map(|(n, p)| pool::Awake { name: n, used: p.used, pinned: false }).collect();
        let limits = pool::Limits { max_live: self.max_live, floor_kb: 0, free_kb: 0, avg_kb: 0 };
        for name in pool::to_sleep(&awake, self.active.as_deref(), &limits) {
            self.close(&name);
        }
    }

    fn close_all(&mut self) {
        for name in self.live.keys().cloned().collect::<Vec<_>>() {
            self.close(&name);
        }
    }

    fn active_view(&self) -> Option<&WebView> {
        self.live.get(self.active.as_deref()?).map(|p| &p.view)
    }

    fn on_ui(&mut self, msg: &str) -> Res {
        let (cmd, arg) = msg.split_once(':').unwrap_or((msg, ""));
        match cmd {
            "open" => self.open(arg, None)?,
            "close" => self.close(arg),
            // ponytail: on Windows, delete/rename straight after closing a live profile can fail
            // while WebView2 still holds the folder. Retry after its process exits when that bites.
            "del" if valid_name(arg) => {
                self.close(arg);
                // On macOS the site data lives outside the folder; remove it as well.
                #[cfg(target_os = "macos")]
                if let Ok(id) = store_id(&self.root.join(arg)) {
                    use wry::WebViewExtDarwin;
                    WebView::remove_data_store(&id, |_| {});
                }
                fs::remove_dir_all(self.root.join(arg))?;
            }
            "ren" => {
                let (old, new) = arg.split_once(':').ok_or("bad rename")?;
                if !valid_name(old) || !valid_name(new) {
                    return Err("Names use letters, digits, - and _ only.".into());
                }
                if self.root.join(new).exists() {
                    return Err(format!("A profile named {new} already exists. Pick another name.").into());
                }
                let reopen = self.active.as_deref() == Some(old);
                self.close(old);
                fs::rename(self.root.join(old), self.root.join(new))?;
                if reopen {
                    self.open(new, None)?;
                }
            }
            "max" => {
                self.max_live = arg.parse::<usize>().map_err(|_| "The limit must be a whole number, 1 or more.")?.max(1);
                fs::write(self.root.join(".max_live"), self.max_live.to_string())?;
                self.evict();
            }
            "go" => drop(self.active_view().map(|v| v.load_url(arg)).transpose()?),
            "back" => drop(self.active_view().map(|v| v.evaluate_script("history.back()")).transpose()?),
            "fwd" => drop(self.active_view().map(|v| v.evaluate_script("history.forward()")).transpose()?),
            "reload" => drop(self.active_view().map(|v| v.reload()).transpose()?),
            // The sidebar's top strip on macOS, under the traffic lights, moves the window.
            "drag" => self.host.window.drag_window()?,
            _ => {} // "ready" and anything unknown: just re-render
        }
        Ok(())
    }

    /// Push current state to the sidebar. Rust's `{:?}` string escaping is valid JS string syntax.
    fn sync(&self, error: &str) {
        let live: Vec<&String> = self.live.keys().collect();
        let url = self.active_view().and_then(|v| v.url().ok()).unwrap_or_default();
        let js = format!(
            "render({:?},{live:?},{:?},{url:?},{});fail({error:?})",
            self.names(),
            self.active.as_deref().unwrap_or(""),
            self.max_live
        );
        let _ = self.ui.evaluate_script(&js);
    }

    fn layout(&self) {
        let (side, content) = self.host.rects();
        let _ = self.ui.set_bounds(side);
        for p in self.live.values() {
            let _ = p.view.set_bounds(content);
        }
    }
}

/// The bench stops opening profiles once free RAM drops under this, so a max-load run
/// cannot push the machine into swap.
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
/// them run, then report RAM, CPU, video state and disk use. Stops early at the free-RAM floor.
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
        if opened > 0 && opened < self.count && free_kb != 0 && free_kb < BENCH_FLOOR_KB {
            self.stopped_early = Some(format!(
                "free RAM fell to {} MB (floor is {} MB)",
                free_kb / 1024,
                BENCH_FLOOR_KB / 1024
            ));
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
    use crate::rules::rules_json;
    use std::{cell::Cell, ffi::CString, path::Path, ptr};
    use webkit2gtk_sys as wk;

    thread_local! {
        /// Null until WebKit has compiled the rules, a few ms after start. A profile opened
        /// before that runs unfiltered until it is next loaded.
        static FILTER: Cell<*mut wk::WebKitUserContentFilter> = const { Cell::new(ptr::null_mut()) };
    }

    pub fn init(store_dir: &Path) {
        let json = glib::Bytes::from_owned(rules_json().into_bytes());
        let _ = std::fs::create_dir_all(store_dir);
        let Ok(dir) = CString::new(store_dir.to_string_lossy().as_bytes()) else { return };
        // SAFETY: all pointers are valid for the call; WebKit copies the path and takes its own
        // reference on the bytes. The store is deliberately never freed (it lives as long as the app).
        unsafe {
            let store = wk::webkit_user_content_filter_store_new(dir.as_ptr());
            wk::webkit_user_content_filter_store_save(
                store,
                c"wisp-hosts".as_ptr(),
                json.to_glib_none().0,
                ptr::null_mut(),
                Some(saved),
                ptr::null_mut(),
            );
        }
    }

    unsafe extern "C" fn saved(store: *mut GObject, result: *mut GAsyncResult, _: gpointer) {
        let mut error = ptr::null_mut();
        // SAFETY: called by GLib on the main thread with the store and result of the save above.
        let filter = unsafe { wk::webkit_user_content_filter_store_save_finish(store.cast(), result, &mut error) };
        if filter.is_null() {
            eprintln!("ad blocking is off: the rule list did not compile");
            if !error.is_null() {
                // SAFETY: a non-null GError out-param is owned by the caller.
                unsafe { glib::ffi::g_error_free(error) };
            }
            return;
        }
        FILTER.with(|f| f.set(filter)); // owned reference, kept for the life of the app
    }

    pub fn apply(view: &wry::WebView) {
        use wry::WebViewExtUnix;
        let filter = FILTER.with(Cell::get);
        if filter.is_null() {
            return;
        }
        let webview = view.webview();
        // SAFETY: `webview` is alive for both calls; the manager belongs to it and takes its
        // own reference on the filter.
        unsafe {
            let manager = wk::webkit_web_view_get_user_content_manager(webview.as_ptr());
            wk::webkit_user_content_manager_add_filter(manager, filter);
        }
    }
}

// ponytail: no ad blocking on Windows yet. Hook WebView2's WebResourceRequested with the same
// host list once there is a Windows machine to run it on.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod adblock {
    pub fn init(_: &std::path::Path) {}
    pub fn apply(_: &wry::WebView) {}
}

// ponytail: no RAM numbers on Windows yet. Add a job-object / process-tree working-set sum
// when the Windows build lands.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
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
        _ => return Err("usage: wisp [--bench <url> <count>]".into()),
    };
    // Bench profiles are throwaway: keep them out of the real profile folder.
    let root = match bench {
        Some(_) => std::env::temp_dir().join(format!("wisp-bench-{}", std::process::id())),
        None => data_root(),
    };

    let event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    #[cfg(target_os = "macos")]
    mac::menu::install();
    let builder = WindowBuilder::new().with_title("wisp").with_inner_size(LogicalSize::new(1280, 800));
    #[cfg(target_os = "macos")]
    let builder = mac::window::configure(builder);
    let window = builder.build(&event_loop)?;
    #[cfg(target_os = "macos")]
    mac::window::after_build(&window);
    let mut app = App::new(Host::new(window), event_loop.create_proxy(), root.clone())?;
    if bench.is_some() {
        app.max_live = usize::MAX; // the bench measures all of them loaded at once
        app.bench = true;
    }

    event_loop.run(move |event, _, flow| {
        let mut done = false;
        match event {
            Event::UserEvent(Msg::Ui(msg)) => {
                let error = app.on_ui(&msg).err().map(|e| e.to_string()).unwrap_or_default();
                app.sync(&error);
                if let Some(b) = bench.as_mut().filter(|b| b.deadline.is_none()) {
                    done = b.step(&mut app); // sidebar is up: start the run
                }
            }
            Event::UserEvent(Msg::Loaded(name)) => {
                app.sync("");
                if let Some(b) = bench.as_mut().filter(|b| !b.settling && name == Bench::last_opened(&app)) {
                    done = b.step(&mut app);
                }
            }
            Event::UserEvent(Msg::Died(name, reason)) => match bench.as_mut() {
                Some(b) => b.died.push(format!("{name}: {reason}")),
                None => {
                    app.close(&name); // back to asleep; its address is kept, a click wakes it
                    app.sync(&format!("{name} stopped ({reason}) and was put to sleep. Click it to wake it."));
                }
            },
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => app.layout(),
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                if bench.is_none() {
                    app.close_all(); // remember each profile's address for next start
                }
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
        if *flow == ControlFlow::Exit {
            return;
        }
        *flow = ControlFlow::Wait;
        if let Some(b) = bench.as_mut() {
            if b.deadline.is_some_and(|d| Instant::now() >= d) {
                done = b.step(&mut app); // page never reported "finished": move on anyway
            }
            if done {
                app.live.clear();
                let _ = fs::remove_dir_all(&root);
                *flow = ControlFlow::Exit;
            } else if let Some(d) = b.deadline {
                *flow = ControlFlow::WaitUntil(d);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::valid_name;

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

    /// Event loop for the window test. GTK accepts any thread, so the test can run in parallel.
    #[cfg(target_os = "linux")]
    fn window_test_event_loop() -> tao::event_loop::EventLoop<super::Msg> {
        use tao::platform::unix::EventLoopBuilderExtUnix;
        tao::event_loop::EventLoopBuilder::<super::Msg>::with_user_event().with_any_thread(true).build()
    }

    /// Event loop for the window test. AppKit only works on the process's main thread; off it,
    /// fail with the reason instead of tao's bare panic.
    // ponytail: libtest (seen on Rust 1.100) runs each test on a thread of its own even with
    // --test-threads=1, so under `cargo test` this assertion fails on macOS. A harness that calls
    // the test body from `main` would host it.
    #[cfg(target_os = "macos")]
    fn window_test_event_loop() -> tao::event_loop::EventLoop<super::Msg> {
        assert!(
            objc2::MainThreadMarker::new().is_some(),
            "AppKit windows need the process's main thread, but this test runs on thread {:?}. \
             It needs --test-threads=1 and a test runner that keeps the test on the main thread.",
            std::thread::current().name()
        );
        tao::event_loop::EventLoopBuilder::<super::Msg>::with_user_event().build()
    }

    /// Handle whatever the GTK loop has ready, then pause briefly.
    #[cfg(target_os = "linux")]
    fn pump() {
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    #[cfg(target_os = "macos")]
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const std::ffi::c_void;
        fn CFRunLoopRunInMode(mode: *const std::ffi::c_void, seconds: f64, return_after_source_handled: u8) -> i32;
    }

    /// Run the main run loop for up to 5 ms: WebKit's replies and the main dispatch queue are
    /// served there. tao's own loop never runs in the test.
    #[cfg(target_os = "macos")]
    fn pump() {
        // SAFETY: called on the main thread (checked when the event loop was built) with
        // CoreFoundation's own default-mode constant.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.005, 1) };
    }

    /// End-to-end check on real webviews against a local site. Covers the live pool, address
    /// restore, per-profile cookies (isolated and persistent), ad blocking, rename and delete.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    #[ignore = "opens a real window. Linux (needs a display): cargo test --release -- --ignored. \
                macOS (needs the main thread): cargo test --release -- --ignored --test-threads=1"]
    fn real_window_pool_restore_isolation_and_ad_block() {
        use super::*;
        use std::{
            io::{Read, Write},
            net::TcpListener,
            sync::{Arc, Mutex},
            thread,
        };

        // Local site that records every path it is asked for. Each page reports the cookie it
        // arrived with, sets one, and embeds an image from a blocked and an allowed host.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let serve = |listener: TcpListener| {
            let seen = seen.clone();
            thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let path = String::from_utf8_lossy(&buf[..n]).split_whitespace().nth(1).unwrap_or("").to_string();
                    let body = if path.starts_with("/page") {
                        format!(
                            "<img src='http://localhost:{port}/hit'><img src='http://127.0.0.1:{port}/control'>\
                             <script>new Image().src='/ck?'+encodeURIComponent(document.cookie);\
                             document.cookie='who='+location.pathname+';max-age=3600'</script>"
                        )
                    } else {
                        String::new()
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    seen.lock().unwrap().push(path);
                }
            });
        };
        if let Ok(v6) = TcpListener::bind(("::1", port)) {
            serve(v6); // "localhost" may resolve to ::1 first
        }
        serve(listener);
        let count = |prefix: &str| seen.lock().unwrap().iter().filter(|p| p.starts_with(prefix)).count();

        let root = std::env::temp_dir().join(format!("wisp-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let event_loop = window_test_event_loop();
        let window = WindowBuilder::new().build(&event_loop).unwrap();
        let mut app = App::new(Host::new(window), event_loop.create_proxy(), root.clone()).unwrap();

        // Run the platform's main loop until `done` holds; panic with `what` after 15 s.
        let wait = |what: &str, done: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(15);
            while !done() {
                assert!(Instant::now() < end, "timed out waiting for {what}; server saw {:?}", seen.lock().unwrap());
                pump();
            }
        };
        let settle = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            wait("settle", &|| Instant::now() >= end);
        };
        let page = |name: &str| format!("http://127.0.0.1:{port}/page-{name}");
        let live = |app: &App| app.live.keys().cloned().collect::<Vec<_>>().join(",");

        settle(800); // let WebKit compile the block list
        app.on_ui("max:2").unwrap();
        for (i, name) in ["a", "b", "c"].into_iter().enumerate() {
            app.open(name, Some(&page(name))).unwrap();
            wait("page to report its cookie", &|| count("/ck?") == i + 1);
            wait("allowed image", &|| count("/control") == i + 1);
        }
        settle(500);

        // Live pool: cap is 2, so the least recently shown profile (a) was unloaded.
        assert_eq!(live(&app), "b,c");
        assert_eq!(fs::read_to_string(root.join("a/last_url")).unwrap(), page("a"));

        // Ad block: the blocked host was never asked for anything.
        assert_eq!(count("/hit"), 0, "blocked host was requested: {:?}", seen.lock().unwrap());

        // Isolation: every profile arrived with no cookie, although a and b set one on this site.
        assert_eq!(seen.lock().unwrap().iter().filter(|p| *p == "/ck?").count(), 3);

        // Restore + persistence: a wakes on its old address and still has its own cookie.
        app.on_ui("open:a").unwrap();
        wait("a to reload with its cookie", &|| count("/ck?who%3D%2Fpage-a") == 1);
        assert_eq!(app.active_view().unwrap().url().unwrap(), page("a"));
        assert_eq!(live(&app), "a,c");

        // Rename and delete act on the folders.
        app.on_ui("ren:c:z").unwrap();
        assert!(root.join("z").is_dir() && !root.join("c").exists());
        assert_eq!(live(&app), "a");
        app.on_ui("del:z").unwrap();
        assert!(!root.join("z").exists());
        assert_eq!(app.names(), ["a", "b"]);

        app.close_all();
        settle(300);
        let _ = fs::remove_dir_all(&root);
    }
}
