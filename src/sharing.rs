//! Sending a whole profile to someone, taking one in, and moving a profile's logins between
//! WebView2 folders (Windows). The sealed format is `share.rs`; this is the app's side: sidebar
//! commands, the hidden webview that reads and writes a profile's site data, and the upload.
//!
//! The site browser.yashnas.xyz holds the sealed bytes until they are fetched once, and never
//! gets the key (it is in the link, after `#`). A profile with a proxy uploads through that proxy
//! or not at all. Nothing is fetched or added before the user says so.
//!
//! **The porter.** Cookies and site storage can only be reached through a webview of the profile.
//! `porter` makes one that is hidden and runs no page scripts. Visiting `https://example.com` to
//! read what that site stored never contacts it: on Windows every request is answered with an empty
//! page by wisp itself (`win::blank`), on macOS the page is given to the view as text. On Linux only
//! cookies are moved.

use super::{App, Msg, Res};
use crate::{
    account, http, json, network,
    record::Logins,
    syncing::Read,
    share::{self, Cookie, Shared, Storage},
    userscripts::js_string,
};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    fs,
    path::Path,
    sync::{Arc, atomic::{AtomicU64, Ordering::SeqCst}, mpsc::Sender},
    time::{Duration, Instant},
};
use wry::{PageLoadEvent, WebContext, WebView, WebViewBuilder};

const API: &str = "https://browser.yashnas.xyz/api/share";
/// The server takes 5 new links a minute. Sharing several profiles waits and asks again.
const PAUSE: Duration = Duration::from_secs(15);
const TRIES: u32 = 10;
/// Site storage in one share, in bytes. The server takes 6 MB in all.
const STORAGE_MAX: usize = 4_000_000;
/// Sites looked at for storage, how long one may take, and how long all of them.
const SITES_MAX: usize = 200;
const SITE_LIMIT: Duration = Duration::from_secs(4);
const JOB_LIMIT: Duration = Duration::from_secs(90);
/// How long the last sites that did not answer in time may still do so, once the porter has left them.
const LATE_LIMIT: Duration = Duration::from_secs(2);
/// How long the porter's browser may take to start.
const START_LIMIT: Duration = Duration::from_secs(10);
/// How long reading a profile's cookies may take, for the user and when it goes to sleep.
#[cfg(windows)]
const COOKIES_LIMIT: Duration = Duration::from_secs(10);
#[cfg(windows)]
const SESSION_LIMIT: Duration = Duration::from_secs(2);
/// How long after a profile's last view closed the browser may still be writing its data to disk,
/// and how long a new view waits for that at most.
const SETTLED: Duration = Duration::from_secs(60);
#[cfg(windows)]
const SETTLE_LIMIT: Duration = Duration::from_secs(4);

/// Both scripts answer `[origin of the page, answer]`: a page that comes late must not be taken for
/// the one asked for now.
const READ_SITE: &str = "(()=>{const o=[];try{for(let i=0;i<localStorage.length;i++){const k=localStorage.key(i);o.push([k,localStorage.getItem(k)])}}catch(e){return JSON.stringify([location.origin,null])}\
                         return JSON.stringify([location.origin,o])})()";

/// What came back from a background thread.
pub enum Answer {
    /// Sent: the id, the word that cancels it, when it ends (ms since 1970) and the link.
    Up(Result<Uploaded, String>),
    /// The server says it is too soon for another link; it is asked again shortly.
    Waiting,
    /// The links that could not be cancelled, and why.
    Cancelled(Vec<Made>, Option<String>),
    Got(Claim, Result<Box<Shared>, String>),
    Finished(Result<(), String>),
}

#[derive(Clone)]
pub struct Claim {
    link: String,
    token: String,
    route: network::Proxy,
}

pub struct Uploaded {
    id: String,
    revoke: String,
    expires: u64,
    link: String,
    /// The way it went up, so it can be taken back the same way.
    proxy: network::Proxy,
}

/// A link that is up, and what cancels it.
pub struct Made {
    name: String,
    id: String,
    revoke: String,
    /// The way it went up.
    proxy: network::Proxy,
}

/// What goes along when a profile is shared.
#[derive(Clone)]
pub struct Choice {
    logins: bool,
    place: bool,
    proxy: bool,
    hours: u32,
}

/// What to do once the porter has been to every site.
pub enum Then {
    Send { choice: Choice, cookies: Vec<Cookie> },
    /// A shared profile is in place: open it and say so.
    Settle { note: String },
    /// For the account: tell the sync's thread what the profile holds.
    Read { cookies: Vec<Cookie>, reply: Sender<Read> },
    /// A profile of the account has its logins now: open it.
    Place { show: bool, url: Option<String> },
    /// (Windows, macOS) The profile's data was read from where its old way out kept it; now write it to
    /// where the new one does. `to` is (macOS) the new proxy, saved once the profile has a new store.
    #[cfg(any(windows, target_os = "macos"))]
    Move { cookies: Vec<Cookie>, wake: bool, seen: bool, to: Option<network::Proxy> },
    /// Moved: wake it again if it was awake. `to` is (macOS) the store it was written to and the proxy,
    /// which the profile takes only now.
    #[cfg(any(windows, target_os = "macos"))]
    Moved { wake: bool, seen: bool, lost: Vec<String>, refused: usize, to: Option<([u8; 16], network::Proxy)> },
}

struct Job {
    id: u64,
    name: String,
    porter: Porter,
    round: Round,
    /// (macOS) The browser is still being asked which sites saved something (`sites_found`).
    asking: bool,
    /// The last sites that were given up have had their time to answer after all (`LATE_LIMIT`).
    waited: bool,
    limit: Instant,
    end: Instant,
    then: Then,
}

/// The porter's way round a profile's sites.
#[derive(Default)]
struct Round {
    /// Sites still to visit. Writing: with what to store there.
    todo: VecDeque<(String, Vec<(String, String)>)>,
    at: Option<(String, Vec<(String, String)>)>,
    /// Sites that did not answer in time. Each gets a second try after the others; those still here
    /// at the end were left out, and the user is told.
    missed: Vec<String>,
    writing: bool,
    got: Storage,
    /// Sites that said what they have, also when that is nothing. What the account has of all others,
    /// asked or not, stays (`record::merge`).
    asked: BTreeSet<String>,
}

impl Round {
    fn miss(&mut self, origin: String) {
        if !self.missed.contains(&origin) {
            self.missed.push(origin);
        }
    }

    /// The time of the site asked for now is over: on to the next one. `late`: so is that of the
    /// whole round, and nothing more is asked for.
    fn next(&mut self, late: bool) {
        if let Some(site) = self.at.take()
            && !self.missed.contains(&site.0)
        {
            self.missed.push(site.0.clone());
            self.todo.push_back(site);
        }
        if late {
            for (origin, _) in std::mem::take(&mut self.todo) {
                self.miss(origin);
            }
        }
        self.at = self.todo.pop_front();
    }

    /// The page of `from` answered. Whether that was the site asked for now, so that the next one is
    /// due. WebView2 can hold an answer back until the porter leaves the page: one from a site that
    /// was given up counts too, and its second try is not needed any more.
    fn said(&mut self, from: &str, said: &json::Json) -> bool {
        let now = self.at.take_if(|(origin, _)| origin == from).is_some();
        if !now && !self.missed.iter().any(|o| o == from) {
            return false;
        }
        self.missed.retain(|o| o != from);
        self.todo.retain(|(o, _)| o != from);
        if self.writing {
            if said.str() != Some("ok") {
                self.missed.push(from.to_string()); // the browser refused it; a second try would end the same
            }
        } else if said.arr().is_none() {
            self.missed.push(from.to_string()); // the browser did not let it look, which is not "nothing"
        } else {
            self.asked.insert(from.to_string());
            let items = share::pairs(said);
            if !items.is_empty() && !self.got.iter().any(|(o, _)| o == from) {
                self.got.push((from.to_string(), items));
            }
        }
        now
    }
}

pub struct Porter {
    pub view: WebView, // declared first so it drops before its context
    _ctx: WebContext,
}

/// What a profile had when its last view closed (Windows). WebView2 forgets cookies without an end
/// date then, which would sign the user out of many sites each time the profile sleeps. The others
/// it writes to disk, but a view that opens before that is done finds none of them, without an error.
/// So all are kept for a while (`SETTLED`), then only those without an end date. In memory only:
/// like in any browser they end when wisp does. Never made on other systems.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Kept {
    cookies: Vec<Cookie>,
    closed: Instant,
    /// These have no other place yet: keep them all, however long it takes.
    whole: bool,
}

#[derive(Default)]
pub struct Sharing {
    /// Counts up with every start, close and cancel: an answer with an older number is stale.
    /// The upload thread watches it, to stop waiting for the server.
    turn: Arc<AtomicU64>,
    /// Jobs of the account are counted apart (`quiet_id`).
    pub quiet: u64,
    job: Option<Job>,
    /// The profile being sent, those still to be sent with `choice`, of `total` in all.
    out: Option<String>,
    queue: VecDeque<String>,
    choice: Option<Choice>,
    total: usize,
    made: Vec<Made>,
    /// The link someone sent, waiting for the user's yes; then what was in it, waiting for another.
    link: Option<(String, [u8; 32])>,
    /// Links that came with it, and which of how many `link` is.
    links: VecDeque<(String, [u8; 32])>,
    at: (usize, usize),
    got: Option<Box<Shared>>,
    claim: Option<Claim>,
    /// The claim token of each link opened since wisp started. The server gives a link to the first token it sees and
    /// frees it for nobody, so another try must say the same one.
    tokens: HashMap<String, String>,
    incoming_profile: Option<String>,
    incoming_route: network::Proxy,
    /// A profile written to disk whose link still needs confirmation.
    imported: Option<(String, String)>,
    /// Cookies of profiles that are asleep, on Windows and Linux. Empty on macOS.
    pub session: HashMap<String, Kept>,
    /// The server to use instead of `API` (self-test only).
    pub server: Option<String>,
    /// How long to wait when the server says it is too soon, instead of `PAUSE` (self-test only).
    pub pause: Option<Duration>,
}

impl Sharing {
    fn api(&self) -> String {
        self.server.clone().unwrap_or_else(|| API.to_string())
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn keep(&mut self, name: &str, cookies: Vec<Cookie>, whole: bool) {
        self.session.insert(name.to_string(), Kept { cookies, closed: Instant::now(), whole });
    }

    /// Let go of the cookies that are on disk by now.
    pub fn slim(&mut self, now: Instant) {
        self.session.retain(|_, kept| {
            if kept.whole || now.duration_since(kept.closed) < SETTLED {
                return true;
            }
            kept.cookies.retain(|c| c.expires == 0);
            kept.cookies.shrink_to_fit();
            !kept.cookies.is_empty()
        });
    }

    /// When `share_step` must run: a site that does not answer is skipped.
    pub fn due(&self) -> Option<Instant> {
        self.job.as_ref().map(|j| j.limit)
    }

    /// Whether the porter brings a profile's logins from one place to another.
    pub fn moves(&self) -> bool {
        #[cfg(any(windows, target_os = "macos"))]
        return self.job.as_ref().is_some_and(|j| matches!(j.then, Then::Move { .. } | Then::Moved { .. }));
        #[cfg(not(any(windows, target_os = "macos")))]
        false
    }

    /// Whether the porter is at work.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Whether `name`'s site data is being moved right now, so it must not open yet.
    pub fn moving(&self, name: &str) -> bool {
        self.imported.as_ref().is_some_and(|(n, _)| n == name)
            || self.job.as_ref().is_some_and(|j| j.name == name && !matches!(j.then, Then::Send { .. } | Then::Read { .. }))
    }

    /// Whether the porter is at `name` with a job that goes on by that name. One that reads for the
    /// account is not: it is given up first (`yield_read`).
    pub fn holds(&self, name: &str) -> bool {
        self.job.as_ref().is_some_and(|j| j.name == name && !matches!(j.then, Then::Read { .. }))
    }

    /// Whether the porter puts the logins of a profile of the account in place.
    pub fn placing(&self) -> bool {
        self.job.as_ref().is_some_and(|j| matches!(j.then, Then::Place { .. }))
    }

    /// The profile whose logins are being put in place.
    pub fn placed_now(&self) -> Option<&String> {
        self.job.as_ref().filter(|j| matches!(j.then, Then::Place { .. })).map(|j| &j.name)
    }

    /// Whether the porter's job is `id`.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub fn at_work(&self, id: u64) -> bool {
        self.job.as_ref().is_some_and(|j| j.id == id)
    }

    /// The number of a job that does not belong to a sharing dialog, so that no upload is stopped by it.
    pub fn quiet_id(&mut self) -> u64 {
        self.quiet += 1;
        1 << 63 | self.quiet
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs() as i64)
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// Some sites by name, the rest by number.
fn some_sites(origins: &[String]) -> String {
    let names: Vec<&str> = origins.iter().take(3).map(|o| o.split_once("://").map_or(o.as_str(), |(_, host)| host)).collect();
    let more = origins.len() - names.len();
    names.join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

/// The server's JSON answer, or its reason in words.
fn answer(r: http::Reply) -> Result<json::Json, String> {
    let body = json::parse(&String::from_utf8_lossy(&r.body)).unwrap_or(json::Json::Null);
    if (200..300).contains(&r.status) {
        return Ok(body);
    }
    Err(body.get("error").and_then(json::Json::str).map_or_else(|| format!("The server answered {}.", r.status), str::to_string))
}

/// `wait` is called when the server says it is too soon; false from it gives up.
fn upload(api: &str, proxy: &network::Proxy, shared: &Shared, hours: u32, mut wait: impl FnMut() -> bool) -> Result<Uploaded, String> {
    let key = share::new_key();
    let sealed = shared.seal(&key)?;
    if sealed.len() > share::MAX_BYTES {
        return Err(format!("The profile is too big to share by link ({} MB). Clear some sites in it first.", sealed.len() / 1_000_000));
    }
    let hours = hours.to_string();
    let headers = [("X-Wisp-Hours", hours.as_str()), ("Content-Type", "application/octet-stream")];
    let mut tries = 0;
    let reply = loop {
        let reply = http::send(proxy, &http::Request { method: "POST", url: api, headers: &headers, body: &sealed, most: 65_536 })?;
        tries += 1;
        if reply.status != 429 || tries >= TRIES || !wait() {
            break reply;
        }
    };
    let got = answer(reply)?;
    let word = |k: &str| got.get(k).and_then(json::Json::str).unwrap_or_default().to_string();
    let id = word("id");
    let link = share::link(&id, &key);
    share::parse_link(&link).ok_or("The server's answer made no sense.")?;
    Ok(Uploaded { id, revoke: word("revoke"), expires: got.get("expires").and_then(json::Json::num).unwrap_or(0.0) as u64, link, proxy: proxy.clone() })
}

fn cancel(api: &str, proxy: &network::Proxy, id: &str, revoke: &str) -> Result<(), String> {
    let headers = [("X-Wisp-Revoke", revoke)];
    answer(http::send(proxy, &http::Request { method: "DELETE", url: &format!("{api}/{id}"), headers: &headers, body: b"", most: 65_536 })?).map(drop)
}

/// The way to cancel a link of the profile in `dir`, which went up through `went`: through the proxy the
/// profile has now, else the one it went up through. A profile that was renamed or deleted since, by hand or
/// by the account, has no folder here any more, and that is no reason to go direct.
fn way_back(dir: &Path, went: &network::Proxy) -> Result<network::Proxy, String> {
    match network::load_checked(dir) {
        Ok(now) if now.is_on() => Ok(now),
        _ if went.is_on() || !dir.is_dir() => Ok(went.clone()),
        now => now,
    }
}

impl Claim {
    fn ask(&self, api: &str, action: &str) -> Result<http::Reply, String> {
        http::send(&self.route, &http::Request {
            method: "POST", url: &format!("{api}/{}/{action}", self.link),
            headers: &[("X-Wisp-Claim", &self.token)], body: b"", most: share::MAX_BYTES + 1024,
        })
    }

    fn reserve(&self, api: &str, key: &[u8; 32]) -> Result<Box<Shared>, String> {
        let response = self.ask(api, "reserve")?;
        if response.status != 200 {
            return Err(answer(response).err().unwrap_or_else(|| "The server's answer made no sense.".to_string()));
        }
        Shared::open(&response.body, key).map(Box::new)
    }

    fn finish(&self, api: &str) -> Result<(), String> {
        let body = answer(self.ask(api, "finish")?)?;
        if body.get("taken") == Some(&json::Json::Bool(true)) { Ok(()) } else { Err("The server did not confirm the link was used.".into()) }
    }

    fn release(self, api: String) {
        std::thread::spawn(move || { let _ = self.ask(&api, "release"); });
    }
}

/// The sites whose storage is worth a look: where the profile is, every site with a cookie, and
/// (Windows) those named in its storage files.
fn sites(place: Option<&str>, cookies: &[Cookie], data: &str) -> Vec<String> {
    let mut all: Vec<String> = place.and_then(share::origin_of).into_iter().collect();
    for folder in data.lines().map(|l| Path::new(l.trim()).join("Local Storage").join("leveldb")) {
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            if file.path().extension().is_some_and(|e| e == "ldb" || e == "log")
                && let Ok(bytes) = fs::read(file.path())
            {
                all.extend(share::scan_origins(&bytes));
            }
        }
    }
    for c in cookies {
        all.push(format!("https://{}", c.domain));
        if !c.host_only && !c.domain.starts_with("www.") && c.domain.parse::<std::net::IpAddr>().is_err() {
            all.push(format!("https://www.{}", c.domain));
        }
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|o| share::valid_origin(o) && seen.insert(o.clone()));
    all.truncate(SITES_MAX);
    all
}

/// Add the sites that WebKit says saved something to those that are guessed (`sites`).
#[cfg(any(target_os = "macos", test))]
fn add_found(todo: &mut VecDeque<(String, Vec<(String, String)>)>, found: Vec<String>) {
    // In front of the guesses: what does not fit the list is not asked, and an account would not have it.
    let mut first: VecDeque<(String, Vec<(String, String)>)> = VecDeque::new();
    for origin in found.into_iter().filter(|o| share::valid_origin(o)) {
        if !first.iter().any(|(o, _)| *o == origin) {
            first.push_back((origin, Vec::new()));
        }
    }
    todo.retain(|(o, _)| !first.iter().any(|(f, _)| f == o));
    first.append(todo);
    first.truncate(SITES_MAX);
    *todo = first;
}

/// Where a profile's cookies are: a webview of it.
pub trait Jar {
    fn all(&self) -> Res<Vec<Cookie>>;
    fn set(&self, c: &Cookie);
}

impl Jar for WebView {
    fn all(&self) -> Res<Vec<Cookie>> {
        #[cfg(windows)]
        let all = crate::win::cookies(self, COOKIES_LIMIT)?;
        #[cfg(not(windows))]
        let all: Vec<Cookie> = self.cookies()?.iter().filter_map(Cookie::from_view).collect();
        Ok(all)
    }

    fn set(&self, c: &Cookie) {
        #[cfg(windows)]
        let put = crate::win::set_cookie(self, c);
        #[cfg(not(windows))]
        let put = self.set_cookie(&c.to_view());
        let _ = put; // one it refuses is seen missing in `put_cookies`
    }
}

/// Every cookie of the view's profile. Only what is sent to someone is cut to what a share holds.
pub fn cookies(view: &impl Jar) -> Res<Vec<Cookie>> {
    view.all()
}

/// Put `list` into the view's profile. How many the browser really kept.
pub fn put_cookies(view: &impl Jar, list: &[Cookie]) -> Res<usize> {
    for c in list {
        view.set(c);
    }
    let kept: std::collections::HashSet<_> = cookies(view)?.into_iter().map(|c| (c.name, c.domain, c.path)).collect();
    Ok(list.iter().filter(|c| kept.contains(&(c.name.clone(), c.domain.clone(), c.path.clone()))).count())
}

impl App {
    fn share_ui(&self, function: &str, fields: &[(&str, String)]) {
        let fields: Vec<String> = fields.iter().map(|(k, v)| format!("{k}:{v}")).collect();
        let _ = self.ui.evaluate_script(&format!("{function}({{{}}})", fields.join(",")));
    }

    fn share_busy(&self, function: &str, text: &str) {
        self.share_ui(function, &[("busy", js_string(text))]);
    }

    /// A hidden webview of `name` that loads nothing from the network. `proxied` says which
    /// WebView2 folder to open it in (Windows): the one of profiles with a proxy, or of those without.
    pub fn porter(&mut self, name: &str, id: u64, proxied: bool) -> Res<Porter> {
        self.porter_in(name, id, proxied, None)
    }

    /// `porter`, but (macOS) in the store and with the proxy of `next` when the profile is moving there.
    fn porter_in(&mut self, name: &str, id: u64, proxied: bool, next: Option<&([u8; 16], network::Proxy)>) -> Res<Porter> {
        let dir = self.root.join(name);
        #[cfg(not(target_os = "macos"))]
        let _ = next;
        // It loads nothing, and if it ever did: a profile with a proxy only through it, and nowhere when
        // that proxy cannot be read.
        #[cfg(target_os = "macos")]
        let store = match next {
            Some((store, _)) => *store,
            None => super::store_id(&dir)?,
        };
        #[cfg(target_os = "macos")]
        if !self.live.contains_key(name) {
            let nowhere = network::Proxy { kind: network::Kind::Http, host: "127.0.0.1".into(), port: 1, ..network::Proxy::default() };
            let net = next.map_or_else(|| network::load_checked(&dir).unwrap_or(nowhere), |(_, net)| net.clone());
            crate::mac::proxy::apply(&store, &net)?;
        }
        let _ = proxied;
        #[cfg(not(windows))]
        let mut ctx = WebContext::new(Some(dir.clone()));
        #[cfg(windows)]
        let (mut ctx, args) = {
            let (env, args) = self.environment(name, proxied)?;
            self.settle(name, &env);
            if proxied {
                crate::win::second_lock(&env, &dir, &super::webview2_name(&dir)?);
            }
            (WebContext::new(Some(env)), args)
        };
        let tx = self.proxy.clone();
        let builder = WebViewBuilder::new_with_web_context(&mut ctx)
            .with_url("about:blank")
            .with_visible(false)
            // As the profile's own view has it: on Windows it is one of the browser's arguments, and
            // WebView2 refuses to open a folder it has open with others.
            .with_autoplay(self.bench)
            .with_javascript_disabled()
            .with_devtools(false)
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = tx.send_event(Msg::PorterAt(id, url));
                }
            });
        #[cfg(target_os = "macos")]
        let builder = {
            use wry::WebViewBuilderExtDarwin;
            builder.with_data_store_identifier(store)
        };
        #[cfg(windows)]
        let builder = {
            use wry::WebViewBuilderExtWindows;
            builder.with_profile_name(super::webview2_name(&dir)?).with_additional_browser_args(args).with_browser_extensions_enabled(true)
        };
        let view = self.host.attach(builder)?;
        #[cfg(windows)]
        crate::win::blank(&view).and_then(|()| crate::win::remember_data(&view, &dir)).map_err(|e| format!("This WebView2 is too old for that ({e}). Update Microsoft Edge WebView2 Runtime."))?;
        self.bring_back(name, &view)?;
        if let Some(kept) = self.sharing.session.get_mut(name) {
            kept.closed = Instant::now(); // this view closes too, at the latest when it is dropped on an error
        }
        Ok(Porter { view, _ctx: ctx })
    }

    /// Close a porter. If that was the last view of its profile, what is in it is kept.
    fn leave(&mut self, name: &str, porter: Porter) {
        if !self.live.contains_key(name) {
            self.keep_session(name, &porter.view);
        }
        drop(porter);
    }

    /// `view` is the last one of `name` and is about to close: keep its cookies (see `Kept`).
    pub fn keep_session(&mut self, name: &str, view: &WebView) {
        // Linux: WebKitGTK writes only cookies with an end date to the profile's folder, and every view
        // has a jar of its own, so also what the porter puts in place would be gone when it closes.
        #[cfg(any(windows, target_os = "linux"))]
        {
            #[cfg(windows)]
            let list = crate::win::cookies(view, SESSION_LIMIT);
            #[cfg(target_os = "linux")]
            let list = cookies(view);
            match list {
                Ok(list) => self.sharing.keep(name, list, false),
                // What was known before is better than nothing.
                Err(_) => {
                    let list = self.sharing.session.remove(name).map(|kept| kept.cookies).unwrap_or_default();
                    self.sharing.keep(name, list, false);
                }
            }
        }
        #[cfg(target_os = "macos")]
        let _ = (name, view);
    }

    /// `name` is about to open in the WebView2 folder `env`. If it closed a moment ago, wait until the
    /// browser is done with its files there: opened sooner, it finds no logins and no site data.
    #[cfg(windows)]
    pub fn settle(&self, name: &str, env: &Path) {
        if self.sharing.session.get(name).is_some_and(|kept| kept.closed.elapsed() < SETTLED) {
            crate::win::settle(&self.root.join(name), env, SETTLE_LIMIT);
        }
    }

    /// Give a view that just opened the cookies its profile had when it closed and this one lacks.
    pub fn bring_back(&self, name: &str, view: &WebView) -> Res {
        let Some(kept) = self.sharing.session.get(name) else { return Ok(()) };
        let key = |c: &Cookie| (c.name.clone(), c.domain.clone(), c.path.clone());
        let have: std::collections::HashSet<_> = cookies(view)?.iter().map(key).collect();
        let now = now();
        let gone: Vec<Cookie> = kept.cookies.iter().filter(|c| (c.expires == 0 || c.expires > now) && !have.contains(&key(c))).cloned().collect();
        if !gone.is_empty() {
            put_cookies(view, &gone)?;
        }
        Ok(())
    }

    /// Send the porter to `todo`, or finish at once when there is nowhere to go. The first site waits
    /// until the porter's own empty page is up (`porter_at`): one asked for before that can be lost.
    pub fn begin(&mut self, id: u64, name: &str, porter: Porter, todo: Storage, writing: bool, then: Then) -> Res {
        let todo: VecDeque<_> = if cfg!(any(windows, target_os = "macos")) { todo.into() } else { VecDeque::new() };
        // macOS has no files to look into for the sites that saved something: WebKit is asked, and
        // answers later.
        let asking = cfg!(target_os = "macos") && !writing;
        #[cfg(target_os = "macos")]
        if asking {
            let tx = self.proxy.clone();
            crate::mac::storage::sites(&porter.view, move |sites| {
                let _ = tx.send_event(Msg::PorterSites(id, sites));
            });
        }
        let (idle, now) = (todo.is_empty() && !asking, Instant::now());
        self.sharing.job = Some(Job { id, name: name.to_string(), porter, round: Round { todo, writing, ..Round::default() }, asking, waited: false, limit: now + START_LIMIT, end: now + JOB_LIMIT, then });
        if idle { self.share_step() } else { Ok(()) }
    }

    /// (macOS) The sites that saved something in the porter's profile.
    #[cfg(target_os = "macos")]
    pub fn sites_found(&mut self, id: u64, found: Vec<String>) -> Res {
        let Some(job) = self.sharing.job.as_mut().filter(|j| j.id == id && j.asking) else { return Ok(()) };
        add_found(&mut job.round.todo, found);
        self.share_step()
    }

    /// On to the next site, or to what comes after the last. Also run at `Sharing::due`, when a site
    /// has not answered.
    pub fn share_step(&mut self) -> Res {
        while let Some(job) = &mut self.sharing.job {
            let now = Instant::now();
            job.asking = false;
            job.round.next(now > job.end);
            // With no site left the porter goes back to its own page, once: that is when a late
            // answer of the last ones comes in.
            let (url, limit) = match &job.round.at {
                Some((origin, _)) => (format!("{origin}/"), SITE_LIMIT),
                None if job.round.missed.is_empty() || job.waited => return self.share_done(),
                None => {
                    job.waited = true;
                    ("about:blank".to_string(), LATE_LIMIT)
                }
            };
            job.limit = now + limit;
            #[cfg(target_os = "macos")]
            let there = if job.round.at.is_some() { crate::mac::storage::blank(&job.porter.view, &url) } else { job.porter.view.load_url(&url).is_ok() };
            #[cfg(not(target_os = "macos"))]
            let there = job.porter.view.load_url(&url).is_ok();
            if there {
                return Ok(());
            }
        }
        Ok(())
    }

    /// The porter's page is up: its first, empty one, or a site, whose storage is now read or written.
    pub fn porter_at(&mut self, id: u64, url: &str) -> Res {
        let tx = self.proxy.clone();
        let Some(job) = self.sharing.job.as_mut().filter(|j| j.id == id) else { return Ok(()) };
        if job.asking {
            return Ok(());
        }
        let round = &mut job.round;
        let Some((origin, items)) = &round.at else { return self.share_step() };
        match share::origin_of(url) {
            Some(here) if here == *origin => {}
            // A site that was given up a moment ago, or no site at all.
            None => return Ok(()),
            Some(here) if round.missed.contains(&here) => return Ok(()),
            // The browser goes to this site's https address by itself: no page can use what the http
            // one stored.
            Some(_) => {
                if let Some((origin, _)) = round.at.take().filter(|_| round.writing) {
                    round.miss(origin);
                }
                return self.share_step();
            }
        }
        let js = if round.writing {
            let items: Vec<String> = items.iter().map(|(k, v)| format!("[{},{}]", js_string(k), js_string(v))).collect();
            // Only on the site it belongs to, whatever page came up.
            format!("(o=>{{let r='ok';try{{if(location.origin==={}){{localStorage.clear();for(const [k,v] of o)localStorage.setItem(k,v)}}}}catch(e){{r='full'}}return JSON.stringify([location.origin,r])}})([{}])", js_string(origin), items.join(","))
        } else {
            READ_SITE.to_string()
        };
        job.porter.view.evaluate_script_with_callback(&js, move |raw| {
            let _ = tx.send_event(Msg::PorterSaid(id, raw));
        })?;
        Ok(())
    }

    /// What the page answered.
    pub fn porter_said(&mut self, id: u64, raw: &str) -> Res {
        let Some(job) = self.sharing.job.as_mut().filter(|j| j.id == id) else { return Ok(()) };
        let Some(found) = json::parse(raw).and_then(|v| json::parse(v.str()?)) else { return Ok(()) };
        let Some([from, said]) = found.arr() else { return Ok(()) };
        if from.str().is_some_and(|from| job.round.said(from, said)) { self.share_step() } else { Ok(()) }
    }

    /// Every site has been visited.
    fn share_done(&mut self) -> Res {
        let Some(job) = self.sharing.job.take() else { return Ok(()) };
        let Job { id, name, porter, then, round: Round { got, missed, asked, .. }, .. } = job;
        // macOS: WebKit writes new cookies to disk a while later, so the store just written is held.
        #[cfg(target_os = "macos")]
        if let Then::Moved { to: Some((store, _)), .. } = &then {
            crate::mac::quit::hold(*store, &porter.view);
        }
        self.leave(&name, porter);
        match then {
            Then::Send { choice, cookies } => {
                if let Err(e) = self.share_send(id, &name, &choice, cookies, got, &missed) {
                    self.share_failed(&e.to_string());
                }
                Ok(())
            }
            Then::Settle { mut note } => {
                if !missed.is_empty() {
                    note.push_str(&format!(" What {} had saved could not be put in place.", some_sites(&missed)));
                }
                self.sharing.imported = Some((name, note));
                self.share_finish()
            }
            Then::Read { cookies, reply } => {
                self.account_say(&name, Some(Logins { cookies, storage: got, asked }), &reply);
                Ok(())
            }
            Then::Place { show, url } => {
                let opened = self.placed(&name, show, url.as_deref(), &missed);
                if missed.is_empty() { opened } else { opened.and_then(|()| Err(format!("What {} had saved in {name} could not be put in place.", some_sites(&missed)).into())) }
            }
            #[cfg(any(windows, target_os = "macos"))]
            Then::Move { mut cookies, wake, seen, to } => {
                // Whatever goes wrong from here on, they are not lost.
                self.sharing.keep(&name, cookies.clone(), true);
                // macOS: written to a new store, which the profile takes when all is there (`Moved`).
                #[cfg(target_os = "macos")]
                let to = match to {
                    Some(net) => {
                        self.drop_next_store(&name); // of a move that did not end
                        Some((network::next_store(&self.root.join(&name))?, net))
                    }
                    None => None,
                };
                #[cfg(windows)]
                let to = to.map(|net| ([0; 16], net)); // always None here: saved before the move
                let id = self.share_turn();
                let porter = self.porter_in(&name, id, self.net.contains_key(&name), to.as_ref())?;
                // It may have been in this folder before: a login it has left since must not come back.
                #[cfg(windows)]
                let _ = crate::win::drop_cookies(&porter.view);
                // Nor what a site has deleted from its storage since. Refused, each site is still emptied as it is written.
                #[cfg(windows)]
                let _ = crate::win::drop_saved(&porter.view, SITE_LIMIT);
                cookies.retain(|c| c.expires == 0 || c.expires > now());
                let refused = cookies.len() - put_cookies(&porter.view, &cookies)?;
                self.begin(id, &name, porter, got, true, Then::Moved { wake, seen, lost: missed, refused, to })
            }
            #[cfg(any(windows, target_os = "macos"))]
            Then::Moved { wake, seen, mut lost, refused, to } => {
                #[cfg(target_os = "macos")]
                if let Some((store, net)) = to {
                    self.take_store(&name, store, &net)?;
                }
                #[cfg(windows)]
                let _ = to;
                end_move(&self.root.join(&name)); // all of it is where the setting looks
                match (wake, seen) {
                    (true, true) => self.open(&name, None)?,
                    (true, false) => self.load(&name, None)?,
                    _ => {}
                }
                lost.extend(missed);
                match (refused, lost.is_empty()) {
                    (0, true) => Ok(()),
                    (0, false) => Err(format!("{name} kept its cookies, but what {} had saved could not be brought along.", some_sites(&lost)).into()),
                    _ => Err(format!("The browser refused {} of {name} with the new setting, so some sites may ask you to sign in again.", plural(refused, "cookie")).into()),
                }
            }
        }
    }

    /// For the account: read all logins of `name`, and send them to `reply`.
    pub fn read_logins(&mut self, name: &str, reply: Sender<Read>) -> Res {
        let id = self.sharing.quiet_id();
        let porter = self.porter(name, id, network::locked(&self.root.join(name)))?;
        // All of them: a profile with too many is named (`sync`), never cut short and called saved.
        // Linux: the porter does not see the session cookies of an awake profile's own view, and what it
        // reads replaces the account's.
        let from = match self.live.get(name) {
            Some(p) if cfg!(target_os = "linux") => &p.view,
            _ => &porter.view,
        };
        let cookies = cookies(from)?;
        let todo = self.share_sites(name, &cookies);
        self.begin(id, name, porter, todo, false, Then::Read { cookies, reply })
    }

    /// The user needs the porter: a sync that reads a profile starts on that one again later.
    pub fn yield_read(&mut self) {
        if let Some(job) = self.sharing.job.take_if(|j| matches!(j.then, Then::Read { .. })) {
            if let Then::Read { reply, .. } = &job.then {
                let _ = reply.send(Read::Busy);
            }
            self.leave(&job.name, job.porter);
        }
    }

    /// The user logs out, or was moved: nothing is sent or taken in any more.
    pub fn share_quit(&mut self) {
        self.yield_read();
        self.share_stop();
        self.sharing.queue.clear();
        self.share_release();
        (self.sharing.link, self.sharing.got) = (None, None);
        self.sharing.links.clear();
    }

    fn share_turn(&mut self) -> u64 {
        self.sharing.turn.fetch_add(1, SeqCst) + 1
    }

    /// The profile's proxy, in changed folders, has its logins and site storage brought along
    /// (Windows: profiles with a proxy and those without live in two WebView2 folders). Its new
    /// settings are saved already, so whatever happens here it cannot open the old way.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn share_move(&mut self, name: &str, was_proxied: bool, wake: bool, seen: bool, to: Option<network::Proxy>) -> Res {
        self.yield_read();
        let id = self.share_turn();
        let porter = self.porter(name, id, was_proxied)?;
        let list = cookies(&porter.view)?;
        let todo = self.share_sites(name, &list);
        self.begin(id, name, porter, todo, false, Then::Move { cookies: list, wake, seen, to })
    }

    fn share_sites(&self, name: &str, list: &[Cookie]) -> Storage {
        let dir = self.root.join(name);
        let place = fs::read_to_string(dir.join("last_url")).unwrap_or_default();
        #[cfg(windows)]
        let data = fs::read_to_string(dir.join(crate::win::DATA_FILE)).unwrap_or_default();
        #[cfg(not(windows))]
        let data = String::new();
        let mut all = sites(Some(place.trim()), list, &data);
        // Where it was, and what the account knows of it: a site can have saved something without
        // leaving a cookie.
        for origin in self.account.files.seen(name).into_iter().chain(self.known_sites(name)) {
            if all.len() < SITES_MAX && !all.contains(&origin) {
                all.push(origin);
            }
        }
        all.into_iter().map(|o| (o, Vec::new())).collect()
    }

    // ---- sending ----

    /// One profile or several (their names with commas between): a link each, one after another.
    fn share_make(&mut self, arg: &str) -> Res {
        let [names, logins, place, proxy, hours] = arg.split('\t').collect::<Vec<_>>()[..] else { return Err("bad share".into()) };
        let hours = hours.parse().ok().filter(|h| [1, 24, 168].contains(h)).ok_or("bad share")?;
        let names: VecDeque<String> = names.split(',').map(str::to_string).collect();
        if let Some(name) = names.iter().find(|n| !super::valid_name(n) || !self.root.join(n).is_dir()) {
            return Err(format!("There is no profile named {name}.").into());
        }
        self.yield_read();
        if self.sharing.job.is_some() {
            return Err("wisp is still busy with another profile. Try again in a moment.".into());
        }
        self.sharing.choice = Some(Choice { logins: logins == "1", place: place == "1", proxy: proxy == "1", hours });
        (self.sharing.total, self.sharing.queue) = (names.len(), names);
        self.sharing.made.clear();
        self.share_next();
        Ok(())
    }

    /// Start on the next profile in the queue; with none left, say that it is over.
    fn share_next(&mut self) {
        let Some(name) = self.sharing.queue.pop_front() else {
            self.sharing.out = None;
            return self.share_ui("shareout", &[("over", "true".to_string())]);
        };
        self.sharing.out = Some(name.clone());
        if let Err(e) = self.share_collect(&name) {
            let turn = self.sharing.turn.load(SeqCst);
            if let Some(job) = self.sharing.job.take_if(|j| j.id == turn) {
                self.leave(&job.name, job.porter);
            }
            self.share_failed(&e.to_string());
        }
    }

    /// The profile being sent got no link: say why, and go on with the others.
    fn share_failed(&mut self, why: &str) {
        let Some(name) = self.sharing.out.take() else { return };
        let through = if self.net.contains_key(&name) { format!("Through {name}'s proxy: ") } else { String::new() };
        self.share_ui("shareout", &[("name", js_string(&name)), ("error", js_string(&format!("Could not make the link. {through}{why}")))]);
        self.share_next();
    }

    /// "work (2 of 5): " when there are several.
    fn share_count(&self, name: &str) -> String {
        match self.sharing.total {
            0 | 1 => String::new(),
            total => format!("{name} ({} of {total}): ", total - self.sharing.queue.len()),
        }
    }

    fn share_collect(&mut self, name: &str) -> Res {
        let Some(choice) = self.sharing.choice.clone() else { return Ok(()) };
        let id = self.share_turn();
        // An awake profile's address is newer than the one in its folder.
        if let Some(url) = self.live.get(name).and_then(super::Profile::address).filter(|u| u.starts_with("http")) {
            let _ = network::write_atomic(&self.root.join(name).join("last_url"), url.as_bytes(), false);
        }
        if !choice.logins {
            return self.share_send(id, name, &choice, Vec::new(), Vec::new(), &[]);
        }
        if self.waits(name) || self.unmoved(name) {
            return Err(format!("Open {name} once first: its logins are not in place yet.").into());
        }
        let count = self.share_count(name);
        self.share_busy("shareout", &if count.is_empty() { format!("Collecting {name}'s logins…") } else { format!("{count}collecting its logins…") });
        let porter = self.porter(name, id, network::locked(&self.root.join(name)))?;
        let mut list = cookies(&porter.view)?;
        list.truncate(share::COOKIES_MAX);
        let todo = self.share_sites(name, &list);
        self.begin(id, name, porter, todo, false, Then::Send { choice, cookies: list })
    }

    /// Stop the run: the links already made stay.
    fn share_stop(&mut self) {
        self.share_turn();
        if let Some(job) = self.sharing.job.take_if(|j| matches!(j.then, Then::Send { .. })) {
            self.leave(&job.name, job.porter);
        }
        let left: Vec<String> = self.sharing.out.take().into_iter().chain(std::mem::take(&mut self.sharing.queue)).collect();
        for name in left {
            self.share_ui("shareout", &[("name", js_string(&name)), ("error", js_string("Not shared: you stopped it."))]);
        }
        self.share_ui("shareout", &[("over", "true".to_string())]);
    }

    fn share_send(&mut self, id: u64, name: &str, choice: &Choice, cookies: Vec<Cookie>, mut storage: Storage, missed: &[String]) -> Res {
        let dir = self.root.join(name);
        if !dir.is_dir() {
            return Err(format!("{name} was renamed or deleted while it was being shared.").into());
        }
        let proxy = network::load_checked(&dir)?; // the upload goes through it, or not at all
        // Small ones first, so one huge site does not keep the others out.
        let size = |items: &[(String, String)]| items.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>();
        storage.sort_by_key(|(_, items)| size(items));
        let (all, mut room) = (storage.len(), STORAGE_MAX);
        storage.retain(|(_, items)| room.checked_sub(size(items)).inspect(|left| room = *left).is_some());
        let dropped = all - storage.len();
        let text = |file: &str| fs::read_to_string(dir.join(file)).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        let mut texts = std::collections::BTreeMap::new();
        if let Some(url) = text("last_url").filter(|u| choice.place && u.starts_with("http")) {
            texts.insert("last_url".to_string(), url);
        }
        if let Some(zoom) = text("zoom").and_then(|z| z.parse::<f64>().ok()) {
            texts.insert("zoom".to_string(), format!("{:.0}", zoom * 100.0));
        }
        texts.extend(crate::identity::FILES.iter().filter_map(|&file| Some((file.to_string(), text(file).filter(|v| crate::identity::valid(file, v))?))));
        let shared = Shared {
            name: name.to_string(),
            texts,
            pinned: self.pinned.contains(name),
            lite: self.lite.contains(name),
            seed: Some(crate::fingerprint::seed(&dir)?),
            proxy: if choice.proxy { proxy.clone() } else { network::Proxy::default() },
            locked: proxy.is_on(),
            cookies,
            storage,
            ..Shared::default()
        };
        let mut parts = Vec::new();
        if choice.logins {
            parts.push(format!("{} from {}", plural(shared.cookies.len(), "cookie"), plural(shared.sites().len(), "site")));
        }
        if shared.proxy.is_on() {
            parts.push("the proxy and its login".to_string());
        }
        if dropped > 0 {
            parts.push(format!("without the saved data of {}, which was too big", plural(dropped, "site")));
        }
        if !missed.is_empty() {
            parts.push(format!("without what {} saved, which could not be read", some_sites(missed)));
        }
        let count = self.share_count(name);
        self.share_ui("shareout", &[("busy", js_string(&format!("{count}{}", if count.is_empty() { "Encrypting and uploading…" } else { "encrypting and uploading…" }))), ("summary", js_string(&parts.join(", ")))]);
        let (tx, api, hours) = (self.proxy.clone(), self.sharing.api(), choice.hours);
        let (turn, pause) = (self.sharing.turn.clone(), self.sharing.pause.unwrap_or(PAUSE));
        std::thread::spawn(move || {
            let up = upload(&api, &proxy, &shared, hours, || {
                let _ = tx.send_event(Msg::Share(id, Answer::Waiting));
                std::thread::sleep(pause);
                turn.load(SeqCst) == id
            });
            let _ = tx.send_event(Msg::Share(id, Answer::Up(up)));
        });
        Ok(())
    }

    /// Cancel every link made, on a thread of its own, each through its profile's proxy like the upload.
    fn share_revoke(&mut self) {
        let turn = self.share_turn();
        let (tx, api) = (self.proxy.clone(), self.sharing.api());
        let made: Vec<_> = std::mem::take(&mut self.sharing.made).into_iter().map(|m| (way_back(&self.root.join(&m.name), &m.proxy), m)).collect();
        std::thread::spawn(move || {
            let (mut kept, mut why) = (Vec::new(), None);
            for (proxy, made) in made {
                if let Err(e) = proxy.and_then(|proxy| cancel(&api, &proxy, &made.id, &made.revoke)) {
                    why = Some(format!("{}: {e}", made.name));
                    kept.push(made);
                }
            }
            let _ = tx.send_event(Msg::Share(turn, Answer::Cancelled(kept, why)));
        });
    }

    /// A background thread is done.
    pub fn share_answer(&mut self, id: u64, answer: Answer) -> Res {
        let current = id == self.sharing.turn.load(SeqCst);
        match answer {
            Answer::Up(up) => {
                let name = self.sharing.out.clone().filter(|_| current);
                let Some(name) = name else {
                    // The dialog was closed or the run stopped meanwhile: nobody has this link, so it goes.
                    if let Ok(up) = up {
                        let api = self.sharing.api();
                        std::thread::spawn(move || cancel(&api, &up.proxy, &up.id, &up.revoke));
                    }
                    return Ok(());
                };
                match up {
                    Ok(up) => {
                        self.share_ui("shareout", &[("name", js_string(&name)), ("link", js_string(&up.link)), ("expires", up.expires.to_string())]);
                        self.sharing.made.push(Made { name, id: up.id, revoke: up.revoke, proxy: up.proxy });
                        self.sharing.out = None;
                        self.share_next();
                    }
                    Err(why) => self.share_failed(&why),
                }
            }
            Answer::Waiting if current => {
                let (total, ready) = (self.sharing.total, self.sharing.made.len());
                self.share_busy("shareout", &format!("Waiting: the server takes 5 links a minute{}", if total > 1 { format!(" ({ready} of {total} ready)…") } else { "…".to_string() }));
            }
            Answer::Cancelled(kept, why) if current => match why {
                None => self.share_ui("shareout", &[("cancelled", "true".to_string())]),
                Some(why) => {
                    self.sharing.made = kept;
                    self.share_ui("shareout", &[("error", js_string(&format!("Could not cancel {why}")))]);
                }
            },
            Answer::Got(claim, got) if current => match got {
                Ok(got) => {
                    self.sharing.link = None;
                    let sites: Vec<String> = got.sites().iter().take(200).map(|s| js_string(s)).collect();
                    let facts = format!(
                        "{{name:{},sites:[{}],cookies:{},proxy:{},locked:{}}}",
                        js_string(&got.name),
                        sites.join(","),
                        got.cookies.len(),
                        js_string(&if got.proxy.is_on() { got.proxy.label() } else { String::new() }),
                        got.locked
                    );
                    self.sharing.got = Some(got);
                    self.sharing.claim = Some(claim);
                    self.share_ui("sharein", &[("got", facts)]);
                }
                Err(why) => {
                    self.release_claim(claim);
                    self.share_ui("sharein", &[("error", js_string(&why))]);
                }
            },
            Answer::Got(claim, _) if claim.route.is_on() => claim.release(self.sharing.api()),
            Answer::Finished(Ok(())) if current => {
                self.sharing.claim = None;
                self.sharing.got = None;
                if let Some((name, note)) = self.sharing.imported.take() {
                    self.share_ui("sharein", &[("done", js_string(&note))]);
                    if self.net.contains_key(&name) || !network::locked(&self.root.join(&name)) { self.open(&name, None)?; }
                }
            }
            Answer::Finished(Err(why)) if current => {
                self.share_ui("sharein", &[("error", js_string(&why))]);
            }
            Answer::Waiting | Answer::Cancelled(..) | Answer::Got(..) | Answer::Finished(_) => {}
        }
        Ok(())
    }

    // ---- taking one in ----

    /// Ask before fetching a pasted or clicked link. False when there is no link in the text.
    pub fn share_offer(&mut self, text: &str) -> bool {
        self.share_offer_through(text, None, network::Proxy::default())
    }

    pub fn share_offer_through(&mut self, text: &str, profile: Option<&str>, route: network::Proxy) -> bool {
        let links = share::parse_links(text);
        if links.is_empty() {
            return false;
        }
        // A page cannot break off profiles that are being sent.
        if self.sharing.link.is_some() || self.sharing.got.is_some() {
            return true; // the open prompt stays with the link the user saw
        }
        if self.sharing.out.is_none() {
            self.sharing.incoming_profile = profile.map(str::to_string);
            self.sharing.incoming_route = route;
            self.sharing.at = (0, links.len());
            self.sharing.links = links.into();
            self.share_present();
        }
        true
    }

    /// An address entered in a profile uses that profile's connection to open its share.
    pub fn share_address(&mut self, text: &str) -> bool {
        let profile = self.active.clone();
        let route = profile.as_ref().and_then(|name| self.net.get(name)).cloned().unwrap_or_default();
        self.share_offer_through(text, profile.as_deref(), route)
    }

    pub fn share_source_renamed(&mut self, old: &str, new: &str) {
        if self.sharing.incoming_profile.as_deref() == Some(old) {
            self.sharing.incoming_profile = Some(new.to_string());
        }
    }

    fn share_receiver_route(&self) -> Res<network::Proxy> {
        let original = &self.sharing.incoming_route;
        let Some(name) = &self.sharing.incoming_profile else { return Ok(original.clone()) };
        let folder = self.root.join(name);
        if folder.is_dir() {
            let latest = network::load_checked(&folder)?;
            return Ok(if latest.is_on() { latest } else { original.clone() });
        }
        if original.is_on() { Ok(original.clone()) } else { Err("The profile that opened the link is no longer here.".into()) }
    }

    /// Ask about the next link, or say that there is none left.
    fn share_present(&mut self) {
        self.share_turn();
        self.share_release();
        self.sharing.got = None;
        self.sharing.link = self.sharing.links.pop_front();
        if self.sharing.link.is_none() {
            return self.share_ui("sharein", &[("over", "true".to_string())]);
        }
        self.sharing.at.0 += 1;
        let (number, total) = self.sharing.at;
        self.share_ui("sharein", &[("ask", "true".to_string()), ("number", number.to_string()), ("total", total.to_string())]);
    }

    fn release_claim(&self, mut claim: Claim) {
        if self.refresh_claim_route(&mut claim).is_ok() { claim.release(self.sharing.api()); }
    }

    fn refresh_claim_route(&self, claim: &mut Claim) -> Res {
        let latest = self.share_receiver_route()?;
        if latest.is_on() || !claim.route.is_on() { claim.route = latest; }
        Ok(())
    }

    fn share_release(&mut self) {
        if let Some(claim) = self.sharing.claim.take() {
            if self.sharing.imported.take().is_none() { self.release_claim(claim); }
        }
    }

    fn share_take(&mut self) -> Res {
        let (link, key) = self.sharing.link.clone().ok_or("There is no link to open.")?;
        let id = self.share_turn();
        let route = self.share_receiver_route()?;
        let new = || account::random::<16>().iter().map(|byte| format!("{byte:02x}")).collect();
        let token = self.sharing.tokens.entry(link.clone()).or_insert_with(new).clone();
        let claim = Claim { link, token, route };
        self.share_busy("sharein", "Opening…");
        let (tx, api) = (self.proxy.clone(), self.sharing.api());
        std::thread::spawn(move || {
            let got = claim.reserve(&api, &key);
            let _ = tx.send_event(Msg::Share(id, Answer::Got(claim, got)));
        });
        Ok(())
    }

    fn share_finish(&mut self) -> Res {
        let mut claim = self.sharing.claim.clone().ok_or("There is no open link to finish.")?;
        self.refresh_claim_route(&mut claim)?;
        let id = self.share_turn();
        let (tx, api) = (self.proxy.clone(), self.sharing.api());
        self.share_busy("sharein", "Confirming…");
        std::thread::spawn(move || {
            let result = claim.finish(&api);
            let _ = tx.send_event(Msg::Share(id, Answer::Finished(result)));
        });
        Ok(())
    }

    /// The user said add it. Its logins are in place before any page of it loads.
    fn share_accept(&mut self) -> Res {
        if self.sharing.imported.is_some() { return self.share_finish(); }
        self.yield_read();
        if self.sharing.job.is_some() {
            return Err("wisp is still busy with another profile. Try again in a moment.".into());
        }
        let got = self.sharing.got.clone().ok_or("There is no profile to add.")?;
        self.share_busy("sharein", &format!("Adding {}…", got.name));
        let name = self.share_adopt(&got)?;
        let result = (|| {
            let id = self.share_turn();
            let porter = self.porter(&name, id, got.locked)?;
            let kept = put_cookies(&porter.view, &got.cookies)?;
            let mut note = format!("Added {name} with {kept} of {}. Sites that keep the login elsewhere will ask you to sign in.", plural(got.cookies.len(), "cookie"));
            if got.locked && !got.proxy.is_on() {
                note.push_str(" Its owner uses a proxy that did not come along, so it opens nothing until you set one in its Network settings, or choose None there.");
            }
            self.begin(id, &name, porter, got.storage, true, Then::Settle { note })
        })();
        if result.is_err() && self.sharing.imported.is_none() { let _ = self.remove(&name); }
        result
    }

    /// The new profile's folder, with everything but its site data.
    pub fn share_adopt(&mut self, got: &Shared) -> Res<String> {
        self.sweep_ghosts();
        let name = (1..1000)
            .map(|n| if n == 1 { got.name.clone() } else { format!("{}-{n}", got.name.chars().take(60).collect::<String>()) })
            .find(|n| !self.root.join(n).exists() && !super::device_path(&self.root.join(n)))
            .ok_or("There are too many profiles with that name.")?;
        let dir = self.root.join(&name);
        fs::create_dir_all(&dir)?;
        let fill = || -> std::io::Result<()> {
            if got.locked {
                fs::write(dir.join(network::LOCK), "")?; // first: from here on it cannot open direct
            }
            if got.proxy.is_on() {
                network::save(&dir, &got.proxy)?;
            }
            if let Some(seed) = got.seed {
                fs::write(dir.join("fp_seed"), seed)?;
            }
            if let Some(url) = got.texts.get("last_url").filter(|u| share::origin_of(u).is_some()) {
                fs::write(dir.join("last_url"), url)?;
            }
            if let Some(zoom) = got.texts.get("zoom").and_then(|z| z.parse::<f64>().ok()).map(|z| z / 100.0).filter(|z| (Self::ZOOM_MIN..=Self::ZOOM_MAX).contains(z)) {
                fs::write(dir.join("zoom"), zoom.to_string())?;
            }
            for file in crate::identity::FILES {
                if let Some(value) = got.texts.get(file).filter(|v| crate::identity::valid(file, v)) {
                    fs::write(dir.join(file), value)?;
                }
            }
            Ok(())
        };
        if let Err(e) = fill() {
            network::forget(&dir);
            let _ = fs::remove_dir_all(&dir); // made a moment ago, nothing of the user's in it
            return Err(format!("Could not add the profile: {e}").into());
        }
        self.ghosts.retain(|(ghost, _)| *ghost != name); // the name is a real profile's
        self.remember_net(&name);
        if got.pinned {
            self.mark(&name, Self::PINNED, true)?;
        }
        if got.lite {
            self.mark(&name, Self::LITE, true)?;
        }
        Ok(name)
    }

    // ---- cookies the user pasted ----

    fn cookies_add(&mut self, arg: &str) -> Res {
        let mut parts = arg.splitn(3, '\t');
        let (Some(name), Some(site), Some(text)) = (parts.next(), parts.next(), parts.next()) else { return Err("bad cookies".into()) };
        if !super::valid_name(name) || !self.root.join(name).is_dir() {
            return Err(format!("There is no profile named {name}.").into());
        }
        let site = site.trim();
        let origin = share::origin_of(&if site.contains("://") { site.to_string() } else { format!("https://{site}") });
        let list = share::parse_cookies(text, origin.as_deref().filter(|o| o.contains('.')), now());
        if list.is_empty() {
            return Err("wisp found no cookies in that. It reads the JSON a cookie extension exports, a cookies.txt file, or name=value pairs with the site filled in.".into());
        }
        let kept = match self.live.get(name) {
            Some(p) => {
                let kept = put_cookies(&p.view, &list)?;
                p.view.reload()?;
                kept
            }
            // Its logins still wait in its record. They come first.
            None if self.waits(name) || self.unmoved(name) => return Err(format!("Open {name} once first: its logins are not in place yet.").into()),
            None => {
                self.yield_read();
                if self.sharing.job.is_some() {
                    return Err("wisp is still busy with another profile. Try again in a moment.".into());
                }
                let id = self.share_turn();
                let porter = self.porter(name, id, network::locked(&self.root.join(name)))?;
                let kept = put_cookies(&porter.view, &list)?;
                self.leave(name, porter);
                kept
            }
        };
        self.touch(name, "l");
        let note = if kept == list.len() { format!("Added {} to {name}.", plural(kept, "cookie")) } else { format!("Added {kept} of {} to {name}. The browser refused the others.", plural(list.len(), "cookie")) };
        self.share_ui("cookiesdone", &[("done", js_string(&note))]);
        Ok(())
    }

    /// Sidebar commands of this file. False for a command that is not one of them. What goes wrong
    /// is shown in the dialog that asked.
    pub fn share_cmd(&mut self, cmd: &str, arg: &str) -> bool {
        let before = self.sharing.turn.load(SeqCst);
        let (dialog, done) = match cmd {
            "share_make" => ("shareout", self.share_make(arg)),
            "share_revoke" => {
                if !self.sharing.made.is_empty() {
                    self.share_revoke();
                }
                ("shareout", Ok(()))
            }
            "share_stop" => {
                self.share_stop();
                ("shareout", Ok(()))
            }
            // The dialog is closed. A link that is up stays up; work still going on stops.
            "share_close" => {
                self.share_turn();
                self.sharing.out = None;
                self.sharing.queue.clear();
                self.sharing.made.clear();
                if let Some(job) = self.sharing.job.take_if(|j| matches!(j.then, Then::Send { .. })) {
                    self.leave(&job.name, job.porter);
                }
                ("shareout", Ok(()))
            }
            "share_offer" => ("sharein", if self.share_offer(arg) { Ok(()) } else { Err("That is not a whole share link. Copy all of it, up to the last letter.".into()) }),
            "share_take" => ("sharein", self.share_take()),
            "share_accept" => ("sharein", self.share_accept()),
            // Leave this link and go on to the next.
            "share_skip" => {
                self.share_present();
                ("sharein", Ok(()))
            }
            "share_drop" => {
                self.share_turn();
                self.share_release();
                (self.sharing.link, self.sharing.got) = (None, None);
                self.sharing.links.clear();
                ("sharein", Ok(()))
            }
            "cookies_add" => ("cookiesdone", self.cookies_add(arg)),
            _ => return false,
        };
        if let Err(e) = done {
            let turn = self.sharing.turn.load(SeqCst);
            if let Some(job) = self.sharing.job.take_if(|j| goes_with_it(j.id, before, turn)) {
                self.leave(&job.name, job.porter);
            }
            self.share_ui(dialog, &[("error", js_string(&e.to_string()))]);
        }
        true
    }
}

/// The porter has one job at a time. A proxy change that moves logins (`moves`) starts one, so it waits
/// while another runs (`busy`): replacing that one would leave its logins half moved.
#[cfg(any(windows, target_os = "macos", test))]
pub fn may_move(moves: bool, busy: bool) -> Res {
    if moves && busy {
        return Err("wisp is still busy with another profile. Try again in a moment.".into());
    }
    Ok(())
}

/// (Windows) What a change of a profile's network settings has to do with its logins.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// They are where the new setting looks for them.
    Stay,
    /// Bring them over from the folder of the profiles with a proxy (`from`) or without.
    Move { from: bool },
    /// A move that did not end is called off: the setting is that of the side that still has them.
    Back,
}

/// `pending`: the side that has the logins of a move that did not end. `was`, `now`: whether the
/// setting before and after has a proxy. `used`: whether there is anything to move at all.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn plan(pending: Option<bool>, was: bool, now: bool, used: bool) -> Plan {
    let from = pending.unwrap_or(was);
    match used {
        true if from != now => Plan::Move { from },
        true if pending.is_some() => Plan::Back,
        _ => Plan::Stay,
    }
}

/// (Windows) In a profile's folder while its logins are on the way to the other WebView2 folder, and
/// after that move was cut short or failed: which side still has all of them. Until it is gone the
/// profile does not open, is not read for the account and is not moved from the other side.
const PENDING_MOVE: &str = "proxy_move";

pub fn pending_move(dir: &Path) -> Option<bool> {
    fs::read_to_string(dir.join(PENDING_MOVE)).ok().map(|side| side == "proxied")
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn mark_move(dir: &Path, from: bool) -> std::io::Result<()> {
    network::write_atomic(&dir.join(PENDING_MOVE), if from { b"proxied" } else { b"direct" }, false)
}

pub fn end_move(dir: &Path) {
    let _ = fs::remove_file(dir.join(PENDING_MOVE));
}

/// Whether wisp, told to quit, may end: what it sends is sent (`idle`) and no logins are half way
/// between two places (`moving`), or the time for that is over (`late`).
pub fn may_quit(late: bool, idle: bool, moving: bool) -> bool {
    late || idle && !moving
}

/// Whether a command that failed takes the porter's job `id` with it. `before` and `now` are the turns
/// from before and after the command.
fn goes_with_it(id: u64, before: u64, now: u64) -> bool {
    id == now && now != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profiles_own_cookies_are_not_cut_to_what_a_share_holds() {
        #[derive(Default)]
        struct Fake(std::cell::RefCell<Vec<Cookie>>);
        impl Jar for Fake {
            fn all(&self) -> Res<Vec<Cookie>> {
                Ok(self.0.borrow().clone())
            }
            fn set(&self, c: &Cookie) {
                self.0.borrow_mut().push(c.clone());
            }
        }
        let many: Vec<Cookie> = (0..share::COOKIES_MAX + 7).map(|i| Cookie { name: format!("c{i}"), domain: "example.com".into(), path: "/".into(), ..Cookie::default() }).collect();
        let new_store = Fake::default();
        assert_eq!(put_cookies(&new_store, &many).unwrap(), many.len(), "all that were put in are there");
        assert_eq!(cookies(&new_store).unwrap().len(), many.len(), "a move reads them all");
    }

    #[test]
    fn a_move_that_did_not_end_is_never_turned_round_from_the_empty_side() {
        // No move pending: as ever.
        assert_eq!(plan(None, false, true, true), Plan::Move { from: false });
        assert_eq!(plan(None, true, false, true), Plan::Move { from: true });
        assert_eq!(plan(None, true, true, true), Plan::Stay);
        assert_eq!(plan(None, false, true, false), Plan::Stay, "a profile never used has nothing to move");
        // Direct to proxied did not end: the logins are still on the direct side. Switching back moves nothing.
        assert_eq!(plan(Some(false), true, false, true), Plan::Back);
        assert_eq!(plan(Some(true), false, true, true), Plan::Back);
        // Saved again, or another proxy: from the side that has them, not from the one the setting names.
        assert_eq!(plan(Some(false), true, true, true), Plan::Move { from: false });
        assert_eq!(plan(Some(true), false, false, true), Plan::Move { from: true });
    }

    #[test]
    fn a_pending_move_is_on_disk_until_it_ends() {
        let dir = std::env::temp_dir().join(format!("wisp-pending-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(pending_move(&dir), None);
        for from in [false, true] {
            mark_move(&dir, from).unwrap();
            assert_eq!(pending_move(&dir), Some(from));
        }
        end_move(&dir);
        assert_eq!(pending_move(&dir), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quit_waits_for_logins_on_the_move() {
        assert!(may_quit(false, true, false));
        assert!(!may_quit(false, true, true), "a move is under way");
        assert!(!may_quit(false, false, false), "still sending");
        assert!(may_quit(true, false, true), "but not for ever");
    }

    #[test]
    fn a_second_move_waits_for_the_first() {
        assert!(may_move(true, true).is_err());
        assert!(may_move(true, false).is_ok());
        assert!(may_move(false, true).is_ok(), "a change that moves nothing is not held up");
    }

    #[test]
    fn a_command_that_fails_leaves_the_move_that_was_already_under_way() {
        // Turn 4 moves a profile's logins. "Still busy", or a pasted half link, starts no turn of its own.
        assert!(!goes_with_it(4, 4, 4));
        // What the failed command started itself does go.
        assert!(goes_with_it(5, 4, 5));
        assert!(!goes_with_it(4, 4, 5));
    }

    #[test]
    fn a_link_is_not_cancelled_directly_after_its_profile_is_gone() {
        let root = std::env::temp_dir().join(format!("wisp-wayback-{}", std::process::id()));
        let (dir, none) = (root.join("work"), network::Proxy::default());
        let _ = fs::remove_dir_all(&root);
        let proxy = |port: &str| network::parse_proxy(&format!("http\tproxy.example.com\t{port}\t\t")).unwrap();
        // Renamed or deleted since (by hand, or by the account): it still goes the way it went up.
        assert_eq!(way_back(&dir, &proxy("1")), Ok(proxy("1")));
        assert_eq!(way_back(&dir, &none), Ok(none.clone()));
        // Another profile has taken the name, or the proxy was taken off: never less than it went up with.
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(way_back(&dir, &proxy("1")), Ok(proxy("1")));
        // Its proxy changed: the one it has now.
        network::save(&dir, &proxy("2")).unwrap();
        assert_eq!(way_back(&dir, &proxy("1")), Ok(proxy("2")));
        assert_eq!(way_back(&dir, &none), Ok(proxy("2")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_closed_profile_keeps_all_cookies_for_a_while_and_then_those_without_an_end_date() {
        let cookie = |name: &str, expires| Cookie { name: name.into(), domain: "example.com".into(), path: "/".into(), expires, ..Cookie::default() };
        let mut sharing = Sharing::default();
        sharing.keep("both", vec![cookie("session", 0), cookie("dated", 1_999_999_999)], false);
        sharing.keep("dated", vec![cookie("dated", 1_999_999_999)], false);
        sharing.keep("moving", vec![cookie("dated", 1_999_999_999)], true);
        let names = |s: &Sharing, p: &str| s.session.get(p).map(|k| k.cookies.iter().map(|c| c.name.clone()).collect::<Vec<_>>());
        let now = Instant::now();
        sharing.slim(now);
        assert_eq!(names(&sharing, "both").unwrap(), ["session", "dated"]);
        assert_eq!(names(&sharing, "dated").unwrap(), ["dated"]);
        sharing.slim(now + SETTLED * 2);
        assert_eq!(names(&sharing, "both").unwrap(), ["session"]);
        assert_eq!(names(&sharing, "dated"), None);
        assert_eq!(names(&sharing, "moving").unwrap(), ["dated"], "they have no other place yet");
    }

    #[test]
    fn sites_that_saved_something_come_before_those_that_are_only_guessed() {
        // A well used profile: cookies of so many sites that the guesses alone fill the list.
        let mut todo: VecDeque<_> = (0..SITES_MAX).map(|n| (format!("https://guess{n}.example"), Vec::new())).collect();
        add_found(&mut todo, vec!["https://saved.example".into(), "https://guess7.example".into()]);
        assert_eq!(todo.len(), SITES_MAX);
        assert_eq!(todo.iter().take(2).map(|s| s.0.as_str()).collect::<Vec<_>>(), ["https://saved.example", "https://guess7.example"]);
        assert_eq!(todo.iter().filter(|s| s.0 == "https://guess7.example").count(), 1);
    }

    /// A round of these sites, and what was said to each question so far.
    fn round(writing: bool, sites: &[&str]) -> Round {
        let mut r = Round { writing, todo: sites.iter().map(|o| (o.to_string(), Vec::new())).collect(), ..Round::default() };
        r.next(false);
        r
    }

    fn at(r: &Round) -> Option<&str> {
        r.at.as_ref().map(|(o, _)| o.as_str())
    }

    #[test]
    fn an_answer_that_comes_after_its_time_still_counts() {
        let (a, b) = ("https://a.example", "https://b.example");
        let items = json::parse(r#"[["k","v"]]"#).unwrap();
        // As seen on Windows: neither answers in time, and each does as soon as the porter has left.
        let mut r = round(false, &[a, b]);
        r.next(false);
        assert_eq!(at(&r), Some(b));
        assert!(!r.said(a, &items), "b is still being asked");
        assert_eq!(at(&r), Some(b));
        r.next(false);
        assert_eq!(at(&r), Some(b), "a needs no second try, b gets one");
        r.next(false);
        assert_eq!((at(&r), r.missed.len()), (None, 1));
        assert!(!r.said(b, &items));
        assert!(r.missed.is_empty());
        assert_eq!(r.got.iter().map(|(o, i)| (o.as_str(), i.len())).collect::<Vec<_>>(), [(a, 1), (b, 1)]);
        assert!(!r.said(a, &items), "a second answer changes nothing");
        assert_eq!(r.got.len(), 2);
    }

    #[test]
    fn a_site_that_never_answers_is_tried_twice_and_named() {
        let (a, b) = ("https://a.example", "https://b.example");
        let mut r = round(false, &[a, b]);
        r.next(false);
        assert!(r.said(b, &json::parse("[]").unwrap()), "in time, so the next one is due");
        r.next(false);
        assert_eq!(at(&r), Some(a));
        r.next(false);
        assert_eq!((at(&r), r.missed.as_slice()), (None, &[a.to_string()][..]));
        assert!(!r.said("https://c.example", &json::parse("[]").unwrap()), "nobody asked it");
        assert!(r.got.is_empty());
        // Out of time as a whole: what is left is named, and not asked.
        let mut r = round(false, &[a, b, "https://c.example"]);
        r.next(true);
        assert_eq!((at(&r), r.missed.len()), (None, 3));
    }

    #[test]
    fn sites_there_was_no_room_or_time_to_ask_keep_what_the_account_had() {
        let known: Vec<String> = (0..SITES_MAX + 50).map(|n| format!("s{n}.example")).collect();
        let cookies: Vec<Cookie> = known.iter().map(|d| Cookie { name: "n".into(), value: "v".into(), domain: d.clone(), host_only: true, path: "/".into(), ..Cookie::default() }).collect();
        let had: Vec<String> = known.iter().map(|d| format!(r#"["https://{d}",[["k","old"]]]"#)).collect();
        let base = format!(r#"{{"wisp":"1","storage":[{}]}}"#, had.join(","));
        let todo = sites(None, &cookies, "");
        assert_eq!(todo.len(), SITES_MAX);
        // The first ones answer, one of them that the browser does not let it look. Then time is over.
        let mut r = round(false, &todo.iter().map(String::as_str).collect::<Vec<_>>());
        for n in 0..20 {
            let from = at(&r).unwrap().to_string();
            assert!(r.said(&from, &json::parse(if n == 7 { "null" } else { "[]" }).unwrap()));
            r.next(n == 19);
        }
        assert!(at(&r).is_none() && r.asked.len() == 19);
        let local = crate::record::Local { name: "work".into(), ..Default::default() };
        let text = crate::record::merge(Some(&base), &local, Some(&Logins { cookies, storage: r.got, asked: r.asked })).unwrap();
        let left = Shared::from_json(&text).unwrap().storage;
        assert_eq!(left.len(), known.len() - 19, "only those that said they have nothing are gone");
        assert!(left.iter().any(|(o, i)| *o == todo[7] && i[0].1 == "old"));
        assert!(r.missed.contains(&todo[7]));
    }

    #[test]
    fn what_the_browser_refuses_to_store_is_missed_also_when_it_says_so_late() {
        let (a, b) = ("https://a.example", "https://b.example");
        let (ok, full) = (json::parse(r#""ok""#).unwrap(), json::parse(r#""full""#).unwrap());
        let mut r = round(true, &[a, b]);
        assert!(r.said(a, &full));
        r.next(false);
        r.next(false);
        assert_eq!(at(&r), Some(b), "its second try");
        assert!(r.said(b, &ok));
        r.next(false);
        assert_eq!((at(&r), r.missed.as_slice()), (None, &[a.to_string()][..]));
    }
}
