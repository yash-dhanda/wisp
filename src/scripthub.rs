//! The app's side of userscripts, pull to refresh and the update notice: sidebar commands,
//! reading a script through a profile, and what the sidebar is told.
//!
//! Reading a script never uses wisp's own network: the profile that met the `.user.js` link
//! loads it in its own page (so through its own proxy), wisp reads the text off that page, and
//! the profile goes back. `@require` and `@resource` files are fetched by that page too. That is
//! Linux. macOS reads all of these as downloads of the profile (`mac::downloads::read`), and Windows
//! with the browser's own loader (`win::read`), over the same connection: the page stays, and a site
//! that allows its pages nothing, as GitHub's raw files, is read all the same. The update check is the one thing here that is wisp's own traffic (see `update`).

use super::{App, Msg, Res};
use crate::{json, update, userscripts as us};
use std::{
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// How long reading one script (page load, text, every @require) may take.
const READ_LIMIT: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(400);
/// The source view shows this much; the file itself is whole.
const VIEW_LIMIT: usize = 200_000;

/// What the page answered to a question of ours.
#[derive(Clone, Copy, Debug)]
pub enum Read {
    /// The text of the page we navigated to. Only where the page does the reading.
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    Text,
    /// The menu commands of the scripts on the page.
    Menu,
    /// How far the @require fetches are. Only where the page does the fetching.
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    Poll,
}

enum Stage {
    /// Waiting for the profile's page to load the script's address.
    Navigate,
    /// Asked for the page's text.
    Text,
    /// The script is known; its @require files are being fetched by the page.
    Requires,
}

struct Fetch {
    profile: String,
    back: Option<String>,
    /// The profile's page was moved to the script's address, so it must go back.
    navigated: bool,
    stage: Stage,
    /// Windows: the script's address, until it is asked for. That waits for the next tick: the click that
    /// was cancelled still ends as a page load, which would take an answer's error off the sidebar.
    #[cfg(windows)]
    first: Option<String>,
    deadline: Instant,
    next_poll: Instant,
    update_of: Option<String>,
    source: String,
    meta: Option<us::Meta>,
    /// macOS and Windows: the number of the file asked for now, and the files that came: (type, bytes).
    #[cfg(any(windows, target_os = "macos"))]
    asked: usize,
    #[cfg(any(windows, target_os = "macos"))]
    files: Vec<(String, Vec<u8>)>,
}

impl Fetch {
    fn new(profile: &str, back: Option<String>, navigated: bool, update_of: Option<String>) -> Fetch {
        Fetch {
            profile: profile.to_string(),
            back,
            navigated,
            stage: if navigated { Stage::Navigate } else { Stage::Text },
            #[cfg(windows)]
            first: None,
            deadline: Instant::now() + READ_LIMIT,
            next_poll: Instant::now(),
            update_of,
            source: String::new(),
            meta: None,
            #[cfg(any(windows, target_os = "macos"))]
            asked: 0,
            #[cfg(any(windows, target_os = "macos"))]
            files: Vec::new(),
        }
    }
}

pub struct Pending {
    source: String,
    require: String,
    resources: String,
    meta: us::Meta,
}

pub struct Hub {
    pub library: us::Library,
    pub pending: Option<Pending>,
    fetch: Option<Fetch>,
    /// While a script is being read, the profile may navigate to its address (see `load`'s
    /// navigation handler, which otherwise turns every `.user.js` link into an install).
    pub reading: Arc<Mutex<bool>>,
    /// What the sidebar shows while a read is going on.
    busy: String,
    pub pull: bool,
    /// Searches from the address box go to Google, not DuckDuckGo.
    pub google: bool,
    pub check_updates: Arc<AtomicBool>,
    /// A newer version the check found, and the one the user dismissed.
    pub update: Option<String>,
    dismissed: Option<String>,
}

/// The page new profiles start on (`.home`, as on Android).
pub fn start_page(root: &Path) -> Option<String> {
    fs::read_to_string(root.join(".home")).ok().map(|url| url.trim().to_string()).filter(|url| url.starts_with("http"))
}

const TRACKING: [&str; 19] = [
    "fbclid", "gclid", "gbraid", "wbraid", "dclid", "msclkid", "yclid", "twclid", "ttclid", "igshid", "mc_eid", "mc_cid",
    "_hsenc", "_hsmi", "ref_src", "ref_url", "li_fat_id", "vero_id", "utm",
];

/// `url` without the query parts that only say where the click came from. Everything else, and the order, stays.
fn strip_tracking(url: &str) -> String {
    let (front, hash) = url.split_at(url.find('#').unwrap_or(url.len()));
    let Some((page, query)) = front.split_once('?') else { return url.to_string() };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|part| {
            let name = part.split('=').next().unwrap_or_default().to_ascii_lowercase();
            !part.is_empty() && !name.starts_with("utm_") && (name == "utm" || !TRACKING.contains(&name.as_str()))
        })
        .collect();
    let query = if kept.is_empty() { String::new() } else { format!("?{}", kept.join("&")) };
    format!("{page}{query}{hash}")
}

#[cfg(target_os = "macos")]
fn copy(text: &str) -> Res {
    let mut pb = std::process::Command::new("/usr/bin/pbcopy").stdin(std::process::Stdio::piped()).spawn()?;
    std::io::Write::write_all(&mut pb.stdin.take().ok_or("could not copy")?, text.as_bytes())?;
    pb.wait()?;
    Ok(())
}

/// Elsewhere the page's own menu copies its address.
#[cfg(not(target_os = "macos"))]
fn copy(_: &str) -> Res {
    Ok(())
}

#[cfg(test)]
mod tracking {
    #[test]
    fn only_the_tracking_parts_go() {
        let cut = super::strip_tracking;
        assert_eq!(cut("https://a.example/p?UTM_source=x&id=5&fbclid=y&b#utm_x"), "https://a.example/p?id=5&b#utm_x");
        assert_eq!(cut("https://a.example/?gclid=1"), "https://a.example/");
        assert_eq!(cut("https://a.example/#x?utm_source=1"), "https://a.example/#x?utm_source=1");
        assert_eq!(cut("https://a.example/p?utm=1"), "https://a.example/p?utm=1");
    }
}

impl Hub {
    pub fn new(root: &Path) -> Hub {
        let flag = |file: &str| App::setting::<u8>(root, file).is_none_or(|v| v != 0);
        Hub {
            library: us::Library::open(&root.join(us::FOLDER)),
            pending: None,
            fetch: None,
            reading: Arc::new(Mutex::new(false)),
            busy: String::new(),
            pull: flag(".pull"),
            google: root.join(".google").is_file(),
            check_updates: Arc::new(AtomicBool::new(flag(".check_updates"))),
            update: None,
            dismissed: None,
        }
    }

    /// The version to offer in the sidebar: found, and not dismissed.
    pub fn update_shown(&self) -> &str {
        match (&self.update, &self.dismissed) {
            (Some(v), d) if d.as_ref() != Some(v) && self.check_updates.load(Ordering::Relaxed) => v,
            _ => "",
        }
    }

    pub fn fetch_due(&self) -> Option<Instant> {
        self.fetch.as_ref().map(|f| if cfg!(any(windows, target_os = "macos")) || matches!(f.stage, Stage::Requires) { f.deadline.min(f.next_poll) } else { f.deadline })
    }
}

/// The "Check for updates" setting for the sidebar; left out where wisp cannot check, which
/// keeps its row hidden.
fn updates_extra(on: bool) -> String {
    if update::supported() { format!("updates:{on},") } else { String::new() }
}

/// Start the background update check: now, then every 12 hours, while the setting is on.
pub fn spawn_update_checks(tx: tao::event_loop::EventLoopProxy<Msg>, on: Arc<AtomicBool>) {
    if !update::supported() {
        return;
    }
    std::thread::spawn(move || {
        let mut last: Option<Instant> = None;
        loop {
            if !on.load(Ordering::Relaxed) {
                last = None; // turning it back on checks soon
            } else if last.is_none_or(|t| t.elapsed() >= update::EVERY) {
                last = Some(Instant::now());
                match update::check() {
                    Ok(Some(version)) => {
                        let _ = tx.send_event(Msg::Update(version));
                    }
                    Ok(None) => {}
                    Err(e) => eprintln!("wisp: could not check for updates: {e}"),
                }
            }
            std::thread::sleep(Duration::from_secs(30));
        }
    });
}

/// Open `update::DOWNLOAD_PAGE` in the user's default browser. The address is a constant and is
/// passed as one argument without a shell, so nothing can be injected into it.
fn open_download_page() -> Res {
    use std::process::Command;
    let url = update::DOWNLOAD_PAGE;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // url.dll's FileProtocolHandler is what ShellExecute runs for a link: the default browser.
        Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).creation_flags(0x0800_0000).spawn()?;
    }
    #[cfg(target_os = "macos")]
    Command::new("open").arg(url).spawn()?;
    #[cfg(not(any(windows, target_os = "macos")))]
    Command::new("xdg-open").arg(url).spawn()?;
    Ok(())
}

fn strings(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|s| us::js_string(s)).collect::<Vec<_>>().join(","))
}

impl App {
    fn ui_call(&self, js: &str) {
        let _ = self.ui.evaluate_script(js);
    }

    fn busy(&mut self, text: &str) {
        self.hub.busy = text.to_string();
        self.ui_call(&format!("scriptbusy({})", us::js_string(text)));
    }

    /// The `render` extra for the settings the hub owns.
    pub fn hub_extra(&self) -> String {
        #[cfg(windows)]
        let dns = format!(",dns:[{},{},{}]", us::js_string(&self.dns.0), us::js_string(&self.dns.1), self.dns.2);
        #[cfg(not(windows))]
        let dns = "";
        format!(
            "pull:{},google:{},home:{},{}update:{},busy:{}{dns}",
            self.hub.pull,
            self.hub.google,
            us::js_string(&start_page(&self.root).unwrap_or_default()),
            updates_extra(self.hub.check_updates.load(Ordering::Relaxed)),
            us::js_string(self.hub.update_shown()),
            us::js_string(&self.hub.busy)
        )
    }

    /// The script a profile starts with, built for it (see `Library::page_script`).
    pub fn page_scripts_for(&self, name: &str) -> String {
        self.hub.library.page_script(name)
    }

    /// Tell every awake page whether pull to refresh is on. The script is always in the page; this
    /// is its switch, so it also runs after each page load (the page starts with it on).
    fn push_pull(&self, only: Option<&str>) {
        let js = format!("window.__wispPull&&window.__wispPull({})", self.hub.pull);
        for (name, p) in &self.live {
            if only.is_none_or(|o| o == name) {
                let _ = p.view.evaluate_script(&js);
            }
        }
    }

    /// A profile finished loading a page (called from `loaded`).
    pub fn hub_loaded(&mut self, name: &str) {
        if !self.hub.pull {
            self.push_pull(Some(name));
        }
        let Some(view) = self.live.get(name).map(|p| &p.view) else { return };
        let Some(f) = self.hub.fetch.as_mut().filter(|f| f.profile == name && matches!(f.stage, Stage::Navigate)) else { return };
        let here = view.url().unwrap_or_default();
        if !here.starts_with("http") || f.back.as_deref() == Some(here.as_str()) {
            return; // the page we left, finishing late
        }
        f.stage = Stage::Text;
        let (tx, who) = (self.proxy.clone(), name.to_string());
        let asked = view.evaluate_script_with_callback("document.body ? document.body.textContent : ''", move |raw| {
            let _ = tx.send_event(Msg::Read(who.clone(), Read::Text, raw));
        });
        if asked.is_err() {
            self.hub.fetch = None;
        }
    }

    /// A profile met a link to a `.user.js`: read it through that profile. Only the visible
    /// profile may start one, and only one at a time.
    pub fn hub_install_link(&mut self, profile: &str, url: &str) -> Res {
        // One whose profile is gone will never be answered, and must not keep this one out.
        if self.hub.fetch.as_ref().is_some_and(|f| !self.live.contains_key(&f.profile)) {
            self.end_read();
        }
        if self.active.as_deref() != Some(profile) || self.hub.fetch.is_some() {
            return Ok(());
        }
        self.begin_read(profile, url, None)
    }

    fn begin_read(&mut self, profile: &str, url: &str, update_of: Option<String>) -> Res {
        if self.hub.fetch.is_some() {
            return Err("Another script is still being read.".into());
        }
        let view = self.live.get(profile).map(|p| &p.view).ok_or("Open a profile first: scripts are read through a profile.")?;
        #[cfg(any(windows, target_os = "macos"))]
        {
            let _ = view;
            self.hub.fetch = Some(Fetch::new(profile, None, false, update_of));
            self.busy("Reading the script through this profile…");
            #[cfg(target_os = "macos")]
            return self.ask_file(url);
            #[cfg(windows)]
            {
                if let Some(f) = self.hub.fetch.as_mut() {
                    (f.first, f.next_poll) = (Some(url.to_string()), Instant::now() + POLL);
                }
                return Ok(());
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        self.read_page(profile, url, update_of, view.url().ok().filter(|u| u.starts_with("http")))
    }

    /// Ask the profile of the fetch for the file at `url`.
    #[cfg(any(windows, target_os = "macos"))]
    fn ask_file(&mut self, url: &str) -> Res {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        let Some(f) = self.hub.fetch.as_mut() else { return Ok(()) };
        f.asked = NEXT.fetch_add(1, Ordering::Relaxed);
        let asked = f.asked;
        let Some(p) = self.live.get(&f.profile) else { return self.fail_read(&format!("Could not read {url}: the profile is asleep.")) };
        #[cfg(target_os = "macos")]
        if let Err(why) = crate::mac::downloads::read(&p.view, url, asked) {
            return self.fail_read(&format!("Could not read {url}: {why}."));
        }
        #[cfg(windows)]
        {
            // The script itself is read as the page would be, with the profile's cookies; what it needs is not.
            let (tx, who, cookies) = (self.proxy.clone(), f.profile.clone(), matches!(f.stage, Stage::Text));
            crate::win::read::file(&p.view, url, cookies, us::MAX_REQUIRE_TOTAL, move |answer| {
                let _ = tx.send_event(Msg::File(who, asked, answer));
            });
        }
        Ok(())
    }

    /// A file the profile was asked for, or why there is none.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn hub_file(&mut self, profile: &str, number: usize, answer: Result<(String, Vec<u8>), String>) -> Res {
        let Some(f) = self.hub.fetch.as_mut().filter(|f| f.profile == profile && f.asked == number) else { return Ok(()) };
        if matches!(f.stage, Stage::Text) {
            let update_of = f.update_of.clone();
            return match answer {
                Ok((_, bytes)) => self.got_source(&String::from_utf8_lossy(&bytes), update_of),
                Err(why) => self.fail_read(&format!("Could not read the script: {why}.")),
            };
        }
        let Some(meta) = f.meta.clone() else { return Ok(()) };
        let wanted = meta.files();
        match answer {
            Ok(file) => f.files.push(file),
            Err(why) => {
                let url = wanted.get(f.files.len()).cloned().unwrap_or_default();
                return self.fail_read(&format!("A file it needs could not be read, so the script was not installed: {url}: {why}."));
            }
        }
        if f.files.iter().map(|(_, b)| b.len()).sum::<usize>() > us::MAX_REQUIRE_TOTAL {
            return self.fail_read("The files it needs are too big.");
        }
        if let Some(url) = wanted.get(f.files.len()) {
            return self.ask_file(url);
        }
        let mut files = std::mem::take(&mut f.files);
        let resources = files.split_off(meta.requires.len());
        let require = files.iter().map(|(_, b)| String::from_utf8_lossy(b).trim_start_matches('\u{feff}').to_string()).collect();
        self.got_files(require, resources.into_iter().map(|(kind, b)| (kind, crate::network::base64(&b))).collect())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn read_page(&mut self, profile: &str, url: &str, update_of: Option<String>, back: Option<String>) -> Res {
        let Some(view) = self.live.get(profile).map(|p| &p.view) else { return Ok(()) };
        *self.hub.reading.lock().unwrap() = true;
        if let Err(e) = view.load_url(url) {
            *self.hub.reading.lock().unwrap() = false;
            return Err(e.into());
        }
        self.hub.fetch = Some(Fetch::new(profile, back, true, update_of));
        self.busy("Reading the script through this profile…");
        Ok(())
    }

    /// Stop reading: the profile's page goes back to where it was.
    fn end_read(&mut self) -> Option<Fetch> {
        *self.hub.reading.lock().unwrap() = false;
        let f = self.hub.fetch.take()?;
        #[cfg(target_os = "macos")]
        crate::mac::downloads::forget_reads(&f.profile);
        if f.navigated
            && f.back.is_some()
            && let Some(p) = self.live.get(&f.profile)
        {
            let _ = p.view.evaluate_script("history.back()");
        }
        self.busy("");
        Some(f)
    }

    fn fail_read(&mut self, why: &str) -> Res {
        self.end_read();
        Err(why.to_string().into())
    }

    /// The page answered. Errors are for the sidebar's error line.
    pub fn hub_read(&mut self, profile: &str, kind: Read, raw: &str) -> Res {
        if matches!(kind, Read::Menu) {
            // From a page, so not to be trusted: ids that are ids, numbers that are numbers, and text shown as text.
            let list = json::parse(raw);
            let items: Vec<String> = list.as_ref().and_then(|l| l.arr()).unwrap_or(&[]).iter().take(50).filter_map(|m| {
                let [id, number, text] = m.arr()? else { return None };
                let (id, number, text) = (id.str()?, number.str()?, text.str()?);
                (us::valid_id(id) && number.parse::<u32>().is_ok()).then(|| strings(&[id.into(), number.into(), text.chars().take(100).collect()]))
            }).collect();
            if self.active.as_deref() == Some(profile) {
                self.ui_call(&format!("scriptmenu([{}],{})", items.join(","), us::js_string(profile)));
            }
            return Ok(());
        }
        let Some(f) = self.hub.fetch.as_ref().filter(|f| f.profile == profile) else { return Ok(()) };
        match (kind, &f.stage) {
            (Read::Text, Stage::Text) => {
                let text = json::parse(raw).and_then(|j| j.str().map(String::from));
                let Some(text) = text else { return self.fail_read("Could not read the script from the page.") };
                let update_of = f.update_of.clone();
                self.got_source(&text, update_of)
            }
            (Read::Poll, Stage::Requires) => {
                let (want, more) = f.meta.as_ref().map_or((0, 0), |m| (m.requires.len(), m.resources.len()));
                let Some(state) = json::parse(raw).filter(|j| j.get("finished").and_then(|v| v.str()) == Some("yes")) else { return Ok(()) };
                if let Some(why) = state.get("fail").and_then(|w| w.str()) {
                    return self.fail_read(&format!(
                        "A required file could not be fetched, so the script was not installed: {why}. The page may block it; try from another site."
                    ));
                }
                let list = |key: &str| -> Vec<String> { state.get(key).and_then(|t| t.arr()).unwrap_or(&[]).iter().filter_map(|t| t.str().map(String::from)).collect() };
                let (texts, resources) = (list("texts"), list("res"));
                if texts.len() != want || resources.len() != more {
                    return self.fail_read("A required file came back empty, so the script was not installed.");
                }
                let resources = resources.iter().map(|r| r.split_once(',').unwrap_or_default()).map(|(kind, data)| (kind.trim_start_matches("data:").trim_end_matches(";base64").to_string(), data.to_string())).collect();
                self.got_files(texts, resources)
            }
            _ => Ok(()),
        }
    }

    /// All the script needs is there: show the install panel. `resources`: type and base64 of each, in the script's order.
    fn got_files(&mut self, require: Vec<String>, resources: Vec<(String, String)>) -> Res {
        let require: String = require.iter().map(|t| format!("{t}\n;\n")).collect();
        if require.len() > us::MAX_REQUIRE_TOTAL || resources.iter().map(|(_, b)| b.len()).sum::<usize>() > us::MAX_REQUIRE_TOTAL * 4 / 3 {
            return self.fail_read("The files it needs are too big.");
        }
        let Some(f) = self.end_read() else { return Ok(()) };
        let Some(meta) = f.meta else { return Ok(()) };
        let named: Vec<_> = meta.resources.iter().zip(resources).map(|((name, _), (kind, data))| (name.clone(), kind, data)).collect();
        self.hub.pending = Some(Pending { source: f.source, require, resources: us::resources_js(&named), meta });
        self.show_pending();
        Ok(())
    }

    /// The script text is in: parse it, then fetch its @require files or show the install panel.
    fn got_source(&mut self, text: &str, update_of: Option<String>) -> Res {
        if text.len() > us::MAX_SOURCE {
            return self.fail_read("That script is too big.");
        }
        let meta = match us::parse(text) {
            Ok(m) => m,
            Err(e) => return self.fail_read(&e),
        };
        if let Some(old) = &update_of
            && *old != us::id_for(&meta)
        {
            return self.fail_read("The address gave a different script than the one being updated.");
        }
        if meta.files().is_empty() {
            self.end_read();
            self.hub.pending = Some(Pending { source: text.to_string(), require: String::new(), resources: String::new(), meta });
            self.show_pending();
            return Ok(());
        }
        #[cfg(any(windows, target_os = "macos"))]
        if let (Some(f), Some(first)) = (self.hub.fetch.as_mut(), meta.files().first()) {
            f.stage = Stage::Requires;
            f.source = text.to_string();
            f.meta = Some(meta);
            self.busy("Reading the files the script needs through this profile…");
            return self.ask_file(first);
        }
        let (urls, more) = (strings(&meta.requires), strings(&meta.resources.iter().map(|(_, url)| url.clone()).collect::<Vec<_>>()));
        // The page does the fetching: its own network, so a proxied profile stays on its proxy.
        let js = format!(
            "window.__wispReq={{done:false,fail:null,texts:[],res:[],finished:'no'}};(async()=>{{const R=window.__wispReq;try{{const us={urls},more={more};\
             const get=async u=>{{const r=await fetch(u,{{credentials:'omit'}});if(!r.ok)throw new Error(u+' answered HTTP '+r.status);return r;}};\
             for(const u of us)R.texts.push(await(await get(u)).text());\
             for(const u of more){{const b=await(await get(u)).blob();R.res.push(await new Promise((ok,no)=>{{const f=new FileReader();\
             f.onload=()=>ok(f.result);f.onerror=()=>no(new Error(u));f.readAsDataURL(b);}}));}}}}\
             catch(e){{R.fail=String((e&&e.message)||e);}}R.done=true;R.finished='yes';}})();"
        );
        let Some(f) = self.hub.fetch.as_mut() else { return Ok(()) };
        let view = self.live.get(&f.profile).map(|p| &p.view);
        if view.is_none_or(|v| v.evaluate_script(&js).is_err()) {
            return self.fail_read("The profile went away while reading the script.");
        }
        f.stage = Stage::Requires;
        f.source = text.to_string();
        f.meta = Some(meta);
        f.next_poll = Instant::now() + POLL;
        self.busy("Fetching the script's required files through this profile…");
        Ok(())
    }

    /// Called from the event loop whenever `Hub::fetch_due` has passed.
    pub fn hub_tick(&mut self) -> Res {
        let Some(f) = self.hub.fetch.as_mut() else { return Ok(()) };
        if Instant::now() >= f.deadline {
            return self.fail_read("Reading the script took too long, so it was not installed.");
        }
        // Its web view takes the answer with it: without this, no other script could be read until the time is up.
        if !self.live.contains_key(&f.profile) {
            return self.fail_read("The profile was closed while the script was read, so it was not installed.");
        }
        if Instant::now() < f.next_poll {
            return Ok(());
        }
        f.next_poll = Instant::now() + POLL;
        #[cfg(windows)]
        if let Some(url) = f.first.take() {
            return self.ask_file(&url);
        }
        #[cfg(target_os = "macos")]
        if crate::mac::downloads::read_size(&f.profile) > us::MAX_REQUIRE_TOTAL as u64 {
            return self.fail_read("That script or a file it needs is too big.");
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        if matches!(f.stage, Stage::Requires)
            && let Some(p) = self.live.get(&f.profile)
        {
            let (tx, who) = (self.proxy.clone(), f.profile.clone());
            let _ = p.view.evaluate_script_with_callback("window.__wispReq||null", move |raw| {
                let _ = tx.send_event(Msg::Read(who.clone(), Read::Poll, raw));
            });
        }
        Ok(())
    }

    /// Show the install panel for what is pending.
    fn show_pending(&self) {
        let Some(p) = &self.hub.pending else { return };
        let m = &p.meta;
        let old = self.hub.library.get(&us::id_for(m));
        let mut matches: Vec<String> = m.matches.iter().chain(&m.includes).cloned().collect();
        matches.truncate(30);
        // Each alone, so that a stray bracket cannot pass, and together as they will run.
        let mut checks = vec![p.source.clone()];
        if !p.require.is_empty() {
            checks.extend([p.require.clone(), us::joined(&p.require, &p.source)]);
        }
        let info = format!(
            "{{name:{},version:{},description:{},matches:{},excludes:{},grants:{},runAt:{},noframes:{},requires:{},warnings:{},replaces:{},checks:[{}]}}",
            us::js_string(&m.name),
            us::js_string(&m.version),
            us::js_string(&m.description),
            strings(&matches),
            strings(&m.excludes.iter().chain(&m.exclude_matches).cloned().collect::<Vec<_>>()),
            strings(&m.grants),
            us::js_string(m.run_at.word()),
            m.no_frames,
            strings(&m.files()),
            strings(&m.warnings.iter().cloned().chain(m.notes()).collect::<Vec<_>>()),
            old.map_or("null".to_string(), |o| us::js_string(&o.meta.version)),
            checks.iter().map(|c| us::js_string(c)).collect::<Vec<_>>().join(",")
        );
        self.ui_call(&format!("scriptpending({info})"));
    }

    /// The list in the Scripts panel.
    fn send_scripts(&self) {
        let here = self.active.as_ref().and_then(|name| self.live.get(name)?.page()).unwrap_or_default();
        let profile = self.active.clone().unwrap_or_default();
        let items: Vec<String> = self
            .hub
            .library
            .scripts
            .iter()
            .map(|s| {
                let m = &s.meta;
                let off = s.off.contains(&profile);
                let runs_here = s.enabled && !off && !profile.is_empty() && m.rules().0.matches(&here);
                let mut matches: Vec<String> = m.matches.iter().chain(&m.includes).cloned().collect();
                matches.truncate(12);
                format!(
                    "{{id:{},name:{},version:{},description:{},enabled:{},off:{off},here:{runs_here},matches:{},grants:{},runAt:{},update:{},warnings:{}}}",
                    us::js_string(&s.id),
                    us::js_string(&m.name),
                    us::js_string(&m.version),
                    us::js_string(&m.description),
                    s.enabled,
                    strings(&matches),
                    strings(&m.grants),
                    us::js_string(m.run_at.word()),
                    m.download_url.is_some() || m.update_url.is_some(),
                    strings(&m.warnings)
                )
            })
            .collect();
        self.ui_call(&format!("scriptlist([{}],{})", items.join(","), us::js_string(&profile)));
        if let Some(view) = self.active_view() {
            let tx = self.proxy.clone();
            let _ = view.evaluate_script_with_callback("window.__wispMenu?window.__wispMenu():[]", move |raw| {
                let _ = tx.send_event(Msg::Read(profile.clone(), Read::Menu, raw));
            });
        }
    }

    /// Sidebar commands of the hub. Returns false for a command that is not one of its own.
    pub fn hub_cmd(&mut self, cmd: &str, arg: &str) -> Res<bool> {
        let id_flag = |arg: &str| -> Res<(String, bool)> {
            let (id, on) = arg.split_once(':').ok_or("bad script command")?;
            if !us::valid_id(id) {
                return Err("There is no such script.".into());
            }
            Ok((id.to_string(), on == "1"))
        };
        match cmd {
            "pull" => {
                self.hub.pull = arg == "1";
                fs::write(self.root.join(".pull"), if self.hub.pull { "1" } else { "0" })?;
                self.push_pull(None);
            }
            "google" => {
                self.hub.google = arg == "1";
                let file = self.root.join(".google");
                if self.hub.google { fs::write(file, "1")? } else if file.exists() { fs::remove_file(file)? }
            }
            "homeset" => {
                let file = self.root.join(".home");
                if arg.starts_with("http") { fs::write(file, arg)? } else if file.exists() { fs::remove_file(file)? }
            }
            // The page on screen, in another profile.
            "elsewhere" => {
                let url = self.active.as_ref().and_then(|name| self.live.get(name)).and_then(|p| p.view.url().ok());
                if let Some(url) = url.filter(|url| url.starts_with("http") && self.active.as_deref() != Some(arg)) {
                    self.open(arg, None)?;
                    if self.active.as_deref() == Some(arg) {
                        self.go(&url)?;
                    }
                }
            }
            "copylink" => {
                if let Some(url) = self.active_view().and_then(|view| view.url().ok()) {
                    copy(&strip_tracking(&url))?;
                }
            }
            "print" => drop(self.active_view().map(|view| view.print()).transpose()?),
            "checkupd" => {
                let on = arg == "1";
                self.hub.check_updates.store(on, Ordering::Relaxed);
                fs::write(self.root.join(".check_updates"), if on { "1" } else { "0" })?;
            }
            "upd_open" => open_download_page()?,
            "upd_dismiss" => self.hub.dismissed = self.hub.update.clone(),
            "scripts" => self.send_scripts(),
            "script_on" => {
                let (id, on) = id_flag(arg)?;
                self.hub.library.set_enabled(&id, on)?;
                self.send_scripts();
            }
            "script_prof" => {
                let (id, off) = id_flag(arg)?;
                let profile = self.active.clone().ok_or("Open a profile first.")?;
                self.hub.library.set_off_for(&id, &profile, off)?;
                self.send_scripts();
            }
            "script_del" if us::valid_id(arg) => {
                self.hub.library.remove(arg)?;
                self.send_scripts();
            }
            "script_menu" => {
                let (profile, number) = arg.split_once(':').and_then(|(p, n)| Some((p, n.parse::<u32>().ok()?))).ok_or("bad script command")?;
                if let Some(view) = self.active_view().filter(|_| self.active.as_deref() == Some(profile)) {
                    view.evaluate_script(&format!("window.__wispMenu&&window.__wispMenu('{number}')"))?;
                }
            }
            "script_view" => {
                let s = self.hub.library.get(arg).ok_or("There is no such script.")?;
                let mut text: String = s.source.chars().take(VIEW_LIMIT).collect();
                if text.len() < s.source.len() {
                    text.push_str("\n… (cut here; the file is longer)");
                }
                self.ui_call(&format!("scriptsource({},{})", us::js_string(&s.meta.name), us::js_string(&text)));
            }
            "script_upd" => {
                let s = self.hub.library.get(arg).ok_or("There is no such script.")?;
                let url = s.meta.download_url.clone().or_else(|| s.meta.update_url.clone()).ok_or("This script has no @downloadURL or @updateURL.")?;
                let profile = self.active.clone().ok_or("Open a profile first: updates are read through it.")?;
                self.begin_read(&profile, &url, Some(arg.to_string()))?;
            }
            "script_paste" => {
                let meta = us::parse(arg)?;
                if arg.len() > us::MAX_SOURCE {
                    return Err("That script is too big.".into());
                }
                if self.hub.fetch.is_some() {
                    return Err("Another script is still being read.".into());
                }
                if meta.files().is_empty() {
                    self.hub.pending = Some(Pending { source: arg.to_string(), require: String::new(), resources: String::new(), meta });
                    self.show_pending();
                } else {
                    // Its @require files are fetched by the visible profile's current page.
                    let profile = self.active.clone().ok_or("Open a profile first: the script's @require files are fetched through it.")?;
                    self.hub.fetch = Some(Fetch::new(&profile, None, false, None));
                    self.got_source(arg, None)?;
                }
            }
            "script_install" => {
                let p = self.hub.pending.take().ok_or("There is nothing to install.")?;
                self.hub.library.install(&p.source, &p.require, &p.resources)?;
                self.ui_call(&format!("scriptinstalled({})", us::js_string(&p.meta.name)));
                self.send_scripts();
            }
            "script_cancel" => {
                self.hub.pending = None;
                self.end_read();
            }
            "script_greasy" => {
                self.active_view().ok_or("Open a profile first: Greasy Fork opens in it.")?;
                self.go("https://greasyfork.org")?;
            }
            "script_apply" => {
                // The profile's scripts are fixed when it wakes: sleep and wake it.
                if let Some(name) = self.active.clone() {
                    self.close(&name);
                    self.open(&name, None)?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The update check found `version`.
    pub fn hub_update_found(&mut self, version: String) {
        self.hub.update = Some(version);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_update_setting_is_offered_only_where_wisp_can_check() {
        for on in [true, false] {
            let want = if cfg!(windows) { format!("updates:{on},") } else { String::new() };
            assert_eq!(super::updates_extra(on), want);
        }
        // The sidebar keeps the row away until a state names the setting.
        let ui = include_str!("ui.html");
        let row = ui.split_once(r#"<div id="o-upd-box" hidden>"#).expect("the row's box").1;
        let row = row.split_once("</div>").unwrap().0;
        assert!(row.contains(r#"id="o-upd""#) && row.contains(r#"id="o-upd-note""#));
    }
}
