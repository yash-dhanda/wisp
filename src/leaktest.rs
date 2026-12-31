//! macOS, part of `wisp --selftest` (alone: `wisp --selftest leaks`): everything a page can set off,
//! in the real app, with and without a proxy, counting what reaches listeners of this Mac.
//!
//! Each thing a page can do has a listener ("ear") of its own, asked for by this Mac's `.local` name
//! (WebKit never proxies 127.0.0.1 or its own bare address). The mock proxy takes every CONNECT to a
//! second server on 127.0.0.1, so an ear only ever hears what went round the proxy. The same pages
//! without a proxy are the control: the ears hear them. Name lookups are heard on the multicast DNS
//! group.

use super::{check, ensure, same, settle, turn, wait_until};
use crate::{App, Host, Msg, network};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream, UdpSocket},
    os::fd::FromRawFd,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};
use tao::{event_loop::EventLoopBuilder, window::WindowBuilder};

/// What a page is made to do, each to an ear of its own.
const EARS: &[&str] = &[
    "page", "img", "css", "font", "iframe", "fetch", "xhr", "beacon", "ping", "ws", "sse", "worker", "preconnect",
    "prefetch", "preload", "modulepreload", "icon", "touchicon", "linkheader", "video", "audio", "hls", "segment",
    "track", "object", "redirect", "redirected", "navredirect", "navredirected", "metarefresh", "form", "csp",
    "download", "dlclick", "literal", "tick", "tickws", "bye", "sw", "swfetch", "slow",
];
/// Addresses that are not this Mac's, so no ear can hear them: with a proxy it must be asked for each.
const LITERALS: [&str; 4] = ["203.0.113.5", "192.0.2.9", "198.51.100.9", "[2001:db8::5]"];

/// The page that does everything once. `@name@` is that ear's address.
const PROBE: &str = r##"<!doctype html><title>probe</title>
<link rel=preconnect href="http://@preconnect@"><link rel=dns-prefetch href="//wisp-dns-prefetch-@run@.local">
<link rel=preconnect href="http://wisp-dns-preconnect-@run@.local"><link rel=prefetch href="http://@prefetch@/p">
<link rel=preload as=fetch href="http://@preload@/p" crossorigin><link rel=modulepreload href="http://@modulepreload@/m.js">
<link rel=icon href="http://@icon@/i.ico"><link rel=apple-touch-icon href="http://@touchicon@/i.png">
<link rel=stylesheet href="http://@css@/s.css">
<style>@font-face{font-family:w;src:url(http://@font@/f.woff)}p{font-family:w}</style>
<p>wisp</p><img src="http://@img@/i"><img src="http://wisp-dns-img-@run@.local/i">
<iframe src="http://@iframe@/frame"></iframe><iframe src="http://@page@/csp"></iframe><iframe src="http://@page@/refresh"></iframe>
<iframe src="http://@download@/file"></iframe><iframe name=dl></iframe><iframe name=sent></iframe>
<a id=ping href="#x" ping="http://@ping@/ping">ping</a><a id=get href="http://@dlclick@/file" target=dl download>get</a>
<a id=look href="http://wisp-dns-link-@run@.local/">link</a>
<form id=f action="http://@form@/post" method=post target=sent><input name=a value=b></form>
<video muted autoplay playsinline preload=auto src="http://@video@/v.mp4" poster="http://@video@/poster.png"></video>
<audio preload=auto src="http://@audio@/a.mp3"></audio>
<video muted autoplay playsinline preload=auto src="http://@hls@/list.m3u8"></video>
<video muted autoplay playsinline preload=auto crossorigin><source src="http://@page@/v.mp4"><track default src="http://@track@/t.vtt"></video>
<object data="http://@object@/o" type="text/html"></object>
<img src="http://@redirect@/go">
<script>
for (const a of [@literals@]) new Image().src = 'http://' + a + ':@literalport@/l';
fetch('http://@fetch@/f').catch(()=>{});
const x = new XMLHttpRequest(); x.open('GET', 'http://@xhr@/x'); x.send();
navigator.sendBeacon('http://@beacon@/b', 'x');
try { new WebSocket('ws://@ws@/ws'); } catch (e) {}
try { new WebSocket('ws://wisp-dns-ws-@run@.local/ws'); } catch (e) {}
try { window.probeEvents = new EventSource('http://@sse@/events'); } catch (e) {}
try { window.probeWorker = new Worker('/worker.js'); } catch (e) {}
for (const id of ['ping', 'get']) document.getElementById(id).click();
document.getElementById('f').submit();
</script>"##;

/// A page that keeps asking, and asks once more while it is being closed.
const TICK: &str = r#"<!doctype html><title>tick</title>tick<script>
setInterval(() => {
  fetch('http://@tick@/t?' + Date.now(), {mode: 'no-cors'}).catch(()=>{});
  new Image().src = 'http://wisp-dns-tick-@run@.local/i?' + Date.now();
  try { new WebSocket('ws://@tickws@/ws'); } catch (e) {}
}, 250);
addEventListener('pagehide', () => { navigator.sendBeacon('http://@bye@/b', 'x'); fetch('http://@bye@/keep', {keepalive: true, mode: 'no-cors'}); });
</script>"#;

/// Served from 127.0.0.1, the one plain-http origin that may have a service worker.
const SW_PAGE: &str = r#"<!doctype html><title>sw</title>sw<script>
const say = s => fetch('/said?' + encodeURIComponent(s));
if (!('serviceWorker' in navigator)) say('none');
else navigator.serviceWorker.register('/sw.js').then(() => navigator.serviceWorker.ready).then(r => { r.active.postMessage(1); say('ready'); }, e => say('refused ' + e));
</script>"#;
const SW_JS: &str = r#"const go = () => fetch('http://@swfetch@/s?' + Date.now(), {mode: 'no-cors'}).catch(()=>{});
addEventListener('install', e => e.waitUntil(go()));
addEventListener('message', () => setInterval(go, 250));
fetch('http://@sw@/script-ran', {mode: 'no-cors'}).catch(()=>{});"#;

/// What the servers know: each ear's `host:port`, the run's tag, and the requests seen.
#[derive(Default)]
struct World {
    at: Mutex<HashMap<&'static str, String>>,
    run: String,
    asked: Mutex<Vec<String>>,
}

impl World {
    fn fill(&self, text: &str) -> String {
        let at = self.at.lock().unwrap();
        let mut out = text.replace("@run@", &self.run);
        out = out.replace("@literals@", &LITERALS.map(|a| format!("'{a}'")).join(","));
        out = out.replace("@literalport@", at["literal"].rsplit(':').next().unwrap_or(""));
        for (name, address) in at.iter() {
            out = out.replace(&format!("@{name}@"), address);
        }
        out
    }

    fn answer(&self, mut s: TcpStream) {
        let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
        let mut buf = [0u8; 8192];
        while let Ok(n @ 1..) = s.read(&mut buf) {
            let head = String::from_utf8_lossy(&buf[..n]).into_owned();
            let target = head.split_whitespace().nth(1).unwrap_or("").to_string();
            self.asked.lock().unwrap().push(target.clone());
            let path = target.split('?').next().unwrap_or("");
            let (mut status, mut more, mut kind) = ("200 OK", String::new(), "text/plain");
            let body = match path {
                "/probe" => {
                    (kind, more) = ("text/html", self.fill("Link: <http://@linkheader@>; rel=preconnect\r\n"));
                    self.fill(PROBE)
                }
                "/tick.html" => {
                    kind = "text/html";
                    self.fill(TICK)
                }
                "/sw.html" => {
                    kind = "text/html";
                    SW_PAGE.to_string()
                }
                "/sw.js" => {
                    kind = "text/javascript";
                    self.fill(SW_JS)
                }
                "/worker.js" => {
                    kind = "text/javascript";
                    self.fill("fetch('http://@worker@/w', {mode: 'no-cors'})")
                }
                "/s.css" => {
                    kind = "text/css";
                    "p{color:red}".into()
                }
                "/csp" => {
                    (kind, more) = ("text/html", self.fill("Content-Security-Policy: img-src 'none'; report-uri http://@csp@/r\r\n"));
                    "<img src='/blocked'>".into()
                }
                "/refresh" => {
                    kind = "text/html";
                    self.fill("<meta http-equiv=refresh content='0;url=http://@metarefresh@/r'>")
                }
                "/go" => {
                    (status, more) = ("302 Found", self.fill("Location: http://@redirected@/there\r\n"));
                    String::new()
                }
                "/away" => {
                    (status, more) = ("302 Found", self.fill("Location: http://@navredirected@/there\r\n"));
                    String::new()
                }
                "/list.m3u8" => {
                    kind = "application/vnd.apple.mpegurl";
                    self.fill("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nhttp://@segment@/s.ts\n#EXT-X-ENDLIST\n")
                }
                "/v.mp4" | "/a.mp3" => {
                    (kind, more) = (if path.ends_with("mp4") { "video/mp4" } else { "audio/mpeg" }, "Accept-Ranges: bytes\r\n".into());
                    "\0".repeat(4096)
                }
                "/events" => {
                    kind = "text/event-stream";
                    "data: x\n\n".into()
                }
                "/file" => {
                    (kind, more) = ("application/octet-stream", "Content-Disposition: attachment; filename=\"leak.bin\"\r\n".into());
                    "x".repeat(2048)
                }
                "/slow" => {
                    // A download that goes on until it is cut off.
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"slow.bin\"\r\nContent-Length: 100000000\r\n\r\n");
                    while s.write_all(&[b'y'; 4096]).is_ok() {
                        thread::sleep(Duration::from_millis(100));
                    }
                    return;
                }
                _ => "ok".into(),
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\n{more}Connection: close\r\n\r\n{body}",
                body.len()
            );
            if s.write_all(reply.as_bytes()).is_err() {
                return;
            }
            let _ = s.shutdown(Shutdown::Write);
        }
    }

    /// Serve `listener` for as long as the run lasts, counting connections in `heard`.
    fn serve(self: &Arc<Self>, listener: TcpListener, heard: Arc<AtomicUsize>) {
        let world = self.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                heard.fetch_add(1, SeqCst);
                let world = world.clone();
                thread::spawn(move || world.answer(stream));
            }
        });
    }
}

/// The mock HTTP proxy. Every CONNECT, to whatever host, is taken to the server behind it.
struct Proxy {
    port: u16,
    asked: Arc<Mutex<Vec<String>>>,
    down: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Proxy {
    fn start(behind: u16) -> io::Result<Proxy> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let proxy = Proxy { port: listener.local_addr()?.port(), asked: Default::default(), down: Default::default(), open: Default::default() };
        let (asked, down, open) = (proxy.asked.clone(), proxy.down.clone(), proxy.open.clone());
        thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if down.load(SeqCst) {
                    break; // the listener goes, and the port refuses from then on
                }
                let (asked, open) = (asked.clone(), open.clone());
                thread::spawn(move || drop(tunnel(client, behind, &asked, &open)));
            }
        });
        Ok(proxy)
    }

    /// Stop answering at all, and cut every tunnel.
    fn kill(&self) {
        self.down.store(true, SeqCst);
        drop(TcpStream::connect(("127.0.0.1", self.port)));
        for s in self.open.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn count(&self, at: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|a| a.eq_ignore_ascii_case(at)).count()
    }
}

fn tunnel(mut client: TcpStream, behind: u16, asked: &Mutex<Vec<String>>, open: &Mutex<Vec<TcpStream>>) -> io::Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") && head.len() < 16384 {
        let mut byte = [0u8];
        client.read_exact(&mut byte)?;
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let Some(target) = head.strip_prefix("CONNECT ").and_then(|r| r.split_whitespace().next()) else {
        asked.lock().unwrap().push(format!("other {}", head.lines().next().unwrap_or("")));
        return client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
    };
    asked.lock().unwrap().push(target.to_string());
    client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
    let server = TcpStream::connect(("127.0.0.1", behind))?;
    open.lock().unwrap().extend([client.try_clone()?, server.try_clone()?]);
    let (mut from_client, mut to_client) = (client.try_clone()?, client);
    let (mut to_server, mut from_server) = (server.try_clone()?, server);
    thread::spawn(move || {
        drop(io::copy(&mut from_client, &mut to_server));
        drop(to_server.shutdown(Shutdown::Write));
    });
    drop(io::copy(&mut from_server, &mut to_client));
    to_client.shutdown(Shutdown::Write)
}

/// Names asked on the multicast DNS group that start with `wisp-dns-`.
fn mdns(run: &str) -> io::Result<Arc<Mutex<Vec<String>>>> {
    // SAFETY: a new UDP socket, two options that take an int, and a bind to a filled-in address; the
    // descriptor is then owned by `socket`.
    let socket = unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let socket = UdpSocket::from_raw_fd(fd);
        let one: libc::c_int = 1;
        for option in [libc::SO_REUSEADDR, libc::SO_REUSEPORT] {
            libc::setsockopt(fd, libc::SOL_SOCKET, option, (&raw const one).cast(), size_of::<libc::c_int>() as libc::socklen_t);
        }
        let mut at: libc::sockaddr_in = std::mem::zeroed();
        at.sin_family = libc::AF_INET as libc::sa_family_t;
        at.sin_port = 5353u16.to_be();
        if libc::bind(fd, (&raw const at).cast(), size_of::<libc::sockaddr_in>() as libc::socklen_t) != 0 {
            return Err(io::Error::last_os_error());
        }
        socket
    };
    let group = Ipv4Addr::new(224, 0, 0, 251);
    let probe = UdpSocket::bind("0.0.0.0:0")?;
    probe.connect("192.0.2.1:9")?; // sends nothing: which address this Mac would send from
    if let std::net::IpAddr::V4(own) = probe.local_addr()?.ip() {
        socket.join_multicast_v4(&group, &own)?;
    }
    let _ = socket.join_multicast_v4(&group, &Ipv4Addr::LOCALHOST);
    let names: Arc<Mutex<Vec<String>>> = Default::default();
    let (log, run) = (names.clone(), run.to_string());
    thread::spawn(move || {
        let mut b = [0u8; 9000];
        while let Ok(n) = socket.recv(&mut b) {
            // A name's labels are sent as they are, so the whole first label is in the packet.
            let text = String::from_utf8_lossy(&b[..n]).into_owned();
            for part in text.split("wisp-dns-").skip(1) {
                if let Some((what, _)) = part.split_once(&format!("-{run}")) {
                    log.lock().unwrap().push(what.to_string());
                }
            }
        }
    });
    Ok(names)
}

struct Lab {
    world: Arc<World>,
    heard: HashMap<&'static str, Arc<AtomicUsize>>,
    /// The port of the server behind the proxy.
    behind: u16,
    names: Arc<Mutex<Vec<String>>>,
}

impl Lab {
    fn start() -> Result<Lab, String> {
        let fail = |e: io::Error| format!("setup: {e}");
        let output = std::process::Command::new("scutil").args(["--get", "LocalHostName"]).output().map_err(fail)?;
        let host = format!("{}.local", String::from_utf8_lossy(&output.stdout).trim().to_lowercase());
        static NEXT_RUN: AtomicUsize = AtomicUsize::new(0);
        let run = format!("{}-{}", std::process::id(), NEXT_RUN.fetch_add(1, SeqCst));
        let world = Arc::new(World { run: run.clone(), ..Default::default() });
        let mut heard = HashMap::new();
        for &name in EARS {
            // Dual-stack: the name has addresses of both kinds.
            let listener = TcpListener::bind("[::]:0").map_err(fail)?;
            world.at.lock().unwrap().insert(name, format!("{host}:{}", listener.local_addr().map_err(fail)?.port()));
            let count = Arc::new(AtomicUsize::new(0));
            world.serve(listener, count.clone());
            heard.insert(name, count);
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(fail)?;
        let behind = listener.local_addr().map_err(fail)?.port();
        world.serve(listener, Default::default());
        let names = mdns(&run).map_err(fail)?;
        Ok(Lab { world, heard, behind, names })
    }

    fn at(&self, ear: &str) -> String {
        self.world.at.lock().unwrap()[ear].clone()
    }

    fn heard(&self, ear: &str) -> usize {
        self.heard[ear].load(SeqCst)
    }

    /// Every ear that has heard anything, and how often.
    fn all(&self) -> Vec<(&'static str, usize)> {
        EARS.iter().filter_map(|&e| Some((e, self.heard(e))).filter(|&(_, n)| n > 0)).collect()
    }

    fn reset(&self) {
        for count in self.heard.values() {
            count.store(0, SeqCst);
        }
        self.world.asked.lock().unwrap().clear();
        self.names.lock().unwrap().clear();
    }


    fn looked_up(&self) -> Vec<String> {
        let mut names = self.names.lock().unwrap().clone();
        names.sort();
        names.dedup();
        names
    }

    fn nothing_round(&self, when: &str) -> Result<(), String> {
        same(&format!("{when}: what went round the proxy"), self.all(), Vec::<(&str, usize)>::new())?;
        same(&format!("{when}: names this Mac looked up itself"), self.looked_up(), Vec::<String>::new())
    }

    /// A profile folder with `proxy` saved, or none, opened at `url`.
    fn open(&self, app: &mut App, name: &str, proxy: Option<&Proxy>, url: &str) -> Result<(), String> {
        let dir = app.root.join(name);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if let Some(proxy) = proxy {
            let proxy = network::Proxy { kind: network::Kind::Http, host: "127.0.0.1".into(), port: proxy.port, ..Default::default() };
            network::save(&dir, &proxy).map_err(|e| e.to_string())?;
            app.remember_net(name);
        }
        turn(|| app.open(name, Some(url))).map_err(|e| format!("open {name}: {e}"))
    }

    fn proxy(&self) -> Result<Proxy, String> {
        Proxy::start(self.behind).map_err(|e| format!("mock proxy: {e}"))
    }

    fn page(&self, path: &str) -> String {
        format!("http://{}/{path}", self.at("page"))
    }
}

fn delete(app: &mut App, name: &str) -> Result<(), String> {
    turn(|| app.on_ui(&format!("del:{name}"))).map_err(|e| format!("del {name}: {e}"))
}

/// The ears a page without a proxy must be heard by, or the run proves nothing about them.
// Downloads and the repeating fetch have their own controls below. WebKit may
// drop individual subresources in this page when its connection pool is busy.
const MUST_HEAR: &[&str] = &["page", "ws", "preconnect"];

fn everything_a_page_sets_off(lab: &Lab, app: &mut App) -> Result<(), String> {
    let url = lab.page("probe");
    lab.reset();
    lab.open(app, "leak-bare", None, &url)?;
    let end = Instant::now() + Duration::from_secs(20);
    wait_until(|| Instant::now() > end || MUST_HEAR.iter().all(|e| lab.heard(e) > 0));
    settle(3000);
    let at = lab.at("navredirect");
    turn(|| app.active_view().map(|v| v.load_url(&format!("http://{at}/away"))));
    settle(2000);
    let control = lab.all();
    let looked = lab.looked_up();
    delete(app, "leak-bare")?;
    println!("    control, no proxy: heard {control:?}; looked up {looked:?}");
    for ear in MUST_HEAR.iter().chain(&["navredirect", "navredirected"]) {
        ensure(lab.heard(ear) > 0, || format!("control: {ear} was not heard without a proxy"))?;
    }
    ensure(!looked.is_empty(), || "control: no name lookup was heard without a proxy".into())?;

    settle(500);
    // Use separate names and listeners: mDNS can retry a direct lookup after its page closed.
    let proxied = Lab::start()?;
    let lab = &proxied;
    let proxy = lab.proxy()?;
    lab.open(app, "leak-proxied", Some(&proxy), &lab.page("probe"))?;
    settle(6000);
    let at = lab.at("navredirect");
    turn(|| app.active_view().map(|v| v.load_url(&format!("http://{at}/away"))));
    settle(2000);
    lab.nothing_round("a proxied page")?;
    for ear in ["page", "navredirect", "navredirected"] {
        ensure(proxy.count(&lab.at(ear)) > 0, || format!("the proxy was never asked for {ear}"))?;
    }
    let came: Vec<_> = control.iter().map(|(ear, _)| ear).filter(|ear| proxy.count(&lab.at(ear)) > 0).collect();
    println!("    observed through the proxy: {came:?}");
    println!("    proxied: {} CONNECTs at the proxy, nothing heard", proxy.asked().len());
    delete(app, "leak-proxied")?;
    settle(1500);
    lab.nothing_round("after the profile was deleted")
}

fn closed_and_deleted(app: &mut App) -> Result<(), String> {
    for proxied in [false, true] {
        // Listeners of this round's own, here and below: a deleted profile's page or worker can ask once
        // more, and the one without a proxy rightly asks directly. Heard by shared ears, that would count
        // as going round the next one's proxy.
        let lab = &Lab::start()?;
        let url = lab.page("tick.html");
        let proxy = lab.proxy()?;
        let through = proxied.then_some(&proxy);
        let name = if proxied { "leak-tick" } else { "leak-tick-bare" };
        lab.open(app, name, through, &url)?;
        settle(2500);
        let ticking = |lab: &Lab| if proxied { proxy.count(&lab.at("tick")) } else { lab.heard("tick") };
        ensure(ticking(lab) > 0, || format!("{name}: the page never asked anything"))?;
        // Asleep, its page gone.
        turn(|| app.close(name));
        settle(3000);
        // Woken, then deleted while it runs.
        turn(|| app.open(name, None)).map_err(|e| e.to_string())?;
        settle(2500);
        delete(app, name)?;
        settle(3000);
        let before = ticking(lab);
        settle(1000);
        same(&format!("{name}: requests after it was deleted"), ticking(lab) - before, 0)?;
        if proxied {
            lab.nothing_round("asleep, woken and deleted")?;
            println!("    proxied: {} CONNECTs, {} of them as the page closed", proxy.asked().len(), proxy.count(&lab.at("bye")));
        } else {
            println!("    control, no proxy: heard {:?}; looked up {:?}", lab.all(), lab.looked_up());
        }
    }
    Ok(())
}

fn downloads_cut_short(app: &mut App) -> Result<(), String> {
    for proxied in [false, true] {
        let lab = &Lab::start()?;
        let url = lab.page("tick.html");
        let slow = format!("http://{}/slow", lab.at("slow"));
        let proxy = lab.proxy()?;
        for (name, deleted) in [("leak-dl-sleep", false), ("leak-dl-del", true)] {
            lab.open(app, name, proxied.then_some(&proxy), &url)?;
            settle(1000);
            turn(|| app.active_view().map(|v| v.load_url(&slow)));
            settle(1500);
            if deleted {
                delete(app, name)?;
            } else {
                turn(|| app.close(name));
            }
            settle(2000);
            if !deleted {
                delete(app, name)?;
            }
        }
        if proxied {
            ensure(proxy.count(&lab.at("slow")) > 0, || format!("the proxy was not asked for the download: {:?}", proxy.asked()))?;
            lab.nothing_round("a download in a profile put to sleep or deleted")?;
        } else {
            ensure(lab.heard("slow") >= 2, || format!("control: the downloads were not heard: {:?}", lab.all()))?;
        }
    }
    Ok(())
}

fn proxy_dies(app: &mut App) -> Result<(), String> {
    let lab = &Lab::start()?;
    let url = lab.page("tick.html");
    let proxy = lab.proxy()?;
    lab.open(app, "leak-dies", Some(&proxy), &url)?;
    settle(2500);
    ensure(proxy.count(&lab.at("tick")) > 0, || "the page never asked anything".into())?;
    proxy.kill();
    settle(5000);
    lab.nothing_round("the proxy gone, the page still running")?;
    // The user tries again: reload, another address, and sleep and wake.
    turn(|| app.active_view().map(|v| v.reload()));
    settle(3000);
    let probe = lab.page("probe");
    turn(|| app.active_view().map(|v| v.load_url(&probe)));
    settle(5000);
    turn(|| app.close("leak-dies"));
    settle(500);
    turn(|| app.open("leak-dies", None)).map_err(|e| e.to_string())?;
    settle(5000);
    lab.nothing_round("the proxy gone, pages asked for again")?;
    delete(app, "leak-dies")
}

fn service_worker(app: &mut App) -> Result<(), String> {
    // The profile without a proxy stays, still asking, while the proxied one is judged.
    let mut control = None;
    for proxied in [false, true] {
        let lab = Lab::start()?;
        // 127.0.0.1 is never proxied, so the page and its worker arrive directly; what the worker asks
        // for itself must not.
        let url = format!("http://127.0.0.1:{}/sw.html", lab.behind);
        let proxy = lab.proxy()?;
        let name = if proxied { "leak-sw" } else { "leak-sw-bare" };
        lab.open(app, name, proxied.then_some(&proxy), &url)?;
        settle(4000);
        let said: Vec<String> = lab.world.asked.lock().unwrap().iter().filter(|p| p.starts_with("/said?")).cloned().collect();
        if said.iter().any(|s| s == "/said?none") {
            println!("    this macOS gives a page in wisp no service worker");
            return delete(app, name);
        }
        same(&format!("{name}: service worker"), said, vec!["/said?ready".to_string()])?;
        if proxied {
            ensure(proxy.count(&lab.at("swfetch")) > 0, || format!("the proxy was not asked: {:?}", proxy.asked()))?;
            turn(|| app.close(name));
            settle(2000);
            delete(app, name)?;
            settle(1000);
            lab.nothing_round("a service worker, awake, asleep and deleted")?;
            delete(app, "leak-sw-bare")?;
            drop(control.take());
        } else {
            ensure(lab.heard("swfetch") > 0 && lab.heard("sw") > 0, || format!("control: the worker was not heard: {:?}", lab.all()))?;
            control = Some(lab);
        }
    }
    Ok(())
}

/// Another wisp, started on the same folder, wakes what was awake: the proxy must be on from its
/// first request.
fn restart(app: &mut App) -> Result<(), String> {
    let root = app.root.join(".restart-root");
    for proxied in [false, true] {
        let lab = &Lab::start()?;
        let url = lab.page("tick.html");
        let proxy = lab.proxy()?;
        let name = if proxied { "leak-again" } else { "leak-again-bare" };
        // Made here, by this run, so its data store is in this run's ledger.
        lab.open(app, name, proxied.then_some(&proxy), &url)?;
        settle(1500);
        turn(|| app.close(name));
        settle(1000);
        let dir = root.join(name);
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        std::fs::rename(app.root.join(name), &dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("last_url"), &url).map_err(|e| e.to_string())?;
        std::fs::write(root.join(".awake"), name).map_err(|e| e.to_string())?;
        lab.reset();
        let before = proxy.count(&lab.at("tick"));
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child = std::process::Command::new(exe).args(["--selftest", "leaks-child"]).arg(&root).spawn().map_err(|e| e.to_string())?;
        let end = Instant::now() + Duration::from_secs(40);
        wait_until(|| child.try_wait().ok().flatten().is_some() || Instant::now() > end);
        let ended = child.try_wait().map_err(|e| e.to_string())?;
        if ended.is_none() {
            let _ = child.kill();
        }
        let _ = child.wait();
        ensure(ended.is_some_and(|s| s.success()), || format!("the second wisp did not end well: {ended:?}"))?;
        if proxied {
            ensure(proxy.count(&lab.at("tick")) > before, || format!("after the restart the proxy was not asked: {:?}", proxy.asked()))?;
            lab.nothing_round("after a restart")?;
        } else {
            ensure(lab.heard("tick") > 0, || "control: the restarted wisp was not heard".into())?;
        }
        std::fs::rename(&dir, app.root.join(name)).map_err(|e| e.to_string())?;
        delete(app, name)?;
    }
    Ok(())
}

/// The second wisp of `restart`: the folder's awake profiles, for a few seconds.
pub fn child(root: &Path) -> Result<(), String> {
    let event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    let window = WindowBuilder::new().with_title("wisp selftest").build(&event_loop).map_err(|e| e.to_string())?;
    turn(|| {
        let mut app = App::new(Host::new(window), event_loop.create_proxy(), root.to_path_buf()).map_err(|e| e.to_string())?;
        app.account.free = true;
        app.restore().map_err(|e| e.to_string())?;
        ensure(!app.live.is_empty(), || "nothing was woken".into())?;
        settle(5000);
        app.close_all();
        settle(300);
        Ok(())
    })
}

pub fn checks(app: &mut App) -> Result<(), String> {
    let lab = Lab::start()?;
    check("nothing a page sets off goes round its profile's proxy", || everything_a_page_sets_off(&lab, app))?;
    check("nor what a page asks while it is put to sleep, woken or deleted", || closed_and_deleted(app))?;
    check("nor a download cut short by sleep or delete", || downloads_cut_short(app))?;
    check("nor anything once the proxy stops answering", || proxy_dies(app))?;
    check("nor what a service worker asks", || service_worker(app))?;
    check("nor the pages a restart wakes", || restart(app))
}
