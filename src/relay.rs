//! A relay on 127.0.0.1 that every profile's pages go through, so the bytes they move can be
//! counted (see `traffic.rs`). Portable: std only, no platform code.
//!
//! The webviews speak HTTP proxy to it: `CONNECT host:port` for secure sites, websockets and (on
//! macOS) plain http too, and absolute-URI requests (`GET http://host/path`) from clients that send
//! those, which are handled as a tunnel to the host's port 80 with the request rewritten to the
//! form a site expects. Each connection must carry `Proxy-Authorization: Basic` with the profile's
//! id as user name and a random per-run token as password; no or wrong credentials get 407, and a
//! profile the relay does not know gets 403. The relay then dials the host directly, or through
//! the profile's own upstream proxy (HTTP CONNECT or SOCKS5, with its login), and pumps bytes both
//! ways on two small threads, counting each chunk.
//!
//! A profile whose upstream proxy is down loads nothing: the relay answers 502 and never falls
//! back to a direct connection. It never prints or logs a host, a user name or a password.

use crate::{
    network::{self, Kind, Proxy},
    traffic::{Counter, Traffic},
};
use std::{
    collections::HashMap,
    fs,
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::{Duration, SystemTime},
};

/// Everything before a tunnel is open (the request, the dial, the login upstream) must happen within this.
const SETUP: Duration = Duration::from_secs(15);
/// A request head longer than this is refused.
const HEAD_MAX: usize = 16 * 1024;
/// Connections at once, over every profile. 30 profiles with a busy page each use a few hundred.
const MAX_OPEN: usize = 4096;
/// Once one side of a tunnel has closed, the other may stay quiet this long before it is closed too.
const HALF_CLOSED: Duration = Duration::from_secs(30);
/// The thread that sets a connection up reads the head and dials: it needs room for the system's name lookup.
const HANDLER_STACK: usize = 256 * 1024;
/// The thread that pumps bytes only reads and writes.
const PUMP_STACK: usize = 64 * 1024;
const CHUNK: usize = 16 * 1024;
/// How many times a client may be told "log in" on one connection before it is closed.
const ASKS: u32 = 4;

/// Where a profile's webviews are told to send their traffic: the relay, with this login.
#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub port: u16,
    pub user: String,
    pub pass: String,
}

/// Debug output hides the token, so a stray `{:?}` can never leak it.
impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint").field("port", &self.port).field("user", &self.user).field("pass", &"<hidden>").finish()
    }
}

struct Shared {
    /// Profile id to the upstream proxy it goes through (`Kind::None` for a direct connection).
    routes: RwLock<HashMap<String, Arc<Proxy>>>,
    traffic: Arc<Traffic>,
    token: String,
    port: u16,
    open: AtomicUsize,
    stop: AtomicBool,
}

/// Counts a connection as open for as long as it lives.
struct Open(Arc<Shared>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Relaxed);
    }
}

/// The relay, started once per run and kept for the life of the process.
pub struct Relay {
    shared: Arc<Shared>,
}

impl Relay {
    /// Listen on a random loopback port. Bytes are counted into `traffic`.
    pub fn start(traffic: Arc<Traffic>) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let shared = Arc::new(Shared {
            routes: RwLock::default(),
            traffic,
            token: token(),
            port: listener.local_addr()?.port(),
            open: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        let accepting = shared.clone();
        thread::Builder::new().name("wisp-relay".into()).spawn(move || accept(&listener, &accepting))?;
        Ok(Self { shared })
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// The login a profile's webviews use for this relay.
    pub fn endpoint(&self, id: &str) -> Endpoint {
        Endpoint { port: self.shared.port, user: id.to_string(), pass: self.shared.token.clone() }
    }

    /// Let the profile `id` through, to its upstream proxy, or direct when `upstream.kind` is
    /// `Kind::None`. Replaces what was set before: connections already open keep their route.
    pub fn register(&self, id: &str, upstream: Proxy) {
        self.shared.routes.write().unwrap().insert(id.to_string(), Arc::new(upstream));
    }

    /// Refuse the profile from now on (it was deleted).
    pub fn unregister(&self, id: &str) {
        self.shared.routes.write().unwrap().remove(id);
    }

    /// Connections open right now.
    pub fn open(&self) -> usize {
        self.shared.open.load(Relaxed)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        drop(TcpStream::connect(("127.0.0.1", self.shared.port))); // wakes the accepting thread to see it
    }
}

/// 32 random bytes as hex, from the system's random source, else from what std's hash keys and the
/// clock give.
fn token() -> String {
    let mut bytes = [0u8; 32];
    if fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).is_err() {
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        for (i, chunk) in bytes.chunks_mut(8).enumerate() {
            let mut hasher = RandomState::new().build_hasher(); // keys from the system's random source
            hasher.write_u128(nanos);
            hasher.write_usize(i);
            hasher.write_u32(std::process::id());
            chunk.copy_from_slice(&hasher.finish().to_ne_bytes());
        }
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    for client in listener.incoming() {
        if shared.stop.load(Relaxed) {
            return;
        }
        let Ok(client) = client else { continue };
        shared.open.fetch_add(1, Relaxed);
        let guard = Open(shared.clone());
        if shared.open.load(Relaxed) > MAX_OPEN {
            continue; // dropped: the client sees the connection close
        }
        let shared = shared.clone();
        // No thread to be had: the closure is dropped, and the client and the guard with it.
        drop(thread::Builder::new().stack_size(HANDLER_STACK).spawn(move || {
            let _guard = guard;
            handle(&shared, client);
        }));
    }
}

/// A request head: the first line's three words and the header lines.
struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn parse(raw: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(raw);
        let mut lines = text.split("\r\n");
        let mut words = lines.next()?.split(' ');
        let (method, target, version) = (words.next()?, words.next()?, words.next()?);
        if words.next().is_some() || method.is_empty() || !version.starts_with("HTTP/1.") {
            return None;
        }
        let mut headers = Vec::new();
        for line in lines.filter(|l| !l.is_empty()) {
            let (name, value) = line.split_once(':').filter(|(n, _)| !n.trim().is_empty())?;
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
        Some(Self { method: method.to_string(), target: target.to_string(), headers })
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// The bytes up to and including the blank line, read one at a time so nothing after the head is
/// taken. `None` when the client leaves, is too slow, or sends too much.
fn read_head(mut client: &TcpStream) -> Option<Vec<u8>> {
    let mut head = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match client.read(&mut byte) {
            Ok(1) if head.len() < HEAD_MAX => head.push(byte[0]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            _ => return None,
        }
    }
    Some(head)
}

/// What the client asked for, once it is known to be allowed to ask.
enum Request {
    /// `CONNECT host:port`.
    Tunnel { host: String, port: u16 },
    /// An absolute `http://` request, as the head to send on.
    Plain { host: String, port: u16, head: Vec<u8> },
    Bad(&'static str),
}

fn classify(head: &Head) -> Request {
    if head.method.eq_ignore_ascii_case("CONNECT") {
        return match split_host_port(&head.target, None) {
            Some((host, port)) => Request::Tunnel { host, port },
            None => Request::Bad("bad CONNECT target"),
        };
    }
    if !head.method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Request::Bad("bad method");
    }
    let Some(rest) = head.target.get(..7).filter(|s| s.eq_ignore_ascii_case("http://")).map(|_| &head.target[7..]) else {
        return Request::Bad("not a proxy request");
    };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return Request::Bad("address with a login");
    }
    let path = match tail.as_bytes().first() {
        None => "/".to_string(),
        Some(b'?') => format!("/{tail}"),
        _ => tail.to_string(),
    };
    if path.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Request::Bad("bad path");
    }
    let Some((host, port)) = split_host_port(authority, Some(80)) else { return Request::Bad("bad host") };
    Request::Plain { head: plain_head(head, &host, port, &path), host, port }
}

/// Headers that belong to this hop only: the relay's own login and the client's wish to keep a connection.
const HOP_BY_HOP: [&str; 7] = ["proxy-authorization", "proxy-connection", "connection", "keep-alive", "te", "upgrade", "proxy-authenticate"];

/// The head to send a site for an absolute-URI request: origin form, the relay's login removed, and
/// `Connection: close` so the exchange is one request long (the client may have meant to send others
/// to other hosts on the same connection).
fn plain_head(head: &Head, host: &str, port: u16, path: &str) -> Vec<u8> {
    let authority = {
        let name = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
        if port == 80 { name } else { format!("{name}:{port}") }
    };
    let mut out = format!("{} {path} HTTP/1.1\r\n", head.method);
    if head.header("host").is_none() {
        out.push_str(&format!("Host: {authority}\r\n"));
    }
    for (name, value) in &head.headers {
        if !HOP_BY_HOP.contains(&name.to_ascii_lowercase().as_str()) {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    out.push_str("Connection: close\r\n\r\n");
    out.into_bytes()
}

/// "host", "host:port", "[v6]" or "[v6]:port" as a checked host (no brackets) and port. With no
/// `default` the port is required.
fn split_host_port(text: &str, default: Option<u16>) -> Option<(String, u16)> {
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        (host, if after.is_empty() { None } else { Some(after.strip_prefix(':')?) })
    } else {
        match text.split_once(':') {
            Some((_, port)) if port.contains(':') => return None,
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        }
    };
    let name_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_') || (text.starts_with('[') && c == ':');
    if host.is_empty() || host.len() > 253 || !host.chars().all(name_char) {
        return None;
    }
    let port = match port {
        Some(p) => p.parse::<u16>().ok().filter(|p| *p != 0)?,
        None => default?,
    };
    Some((host.to_string(), port))
}

/// The profile id in a `Proxy-Authorization: Basic` header whose password is the token.
fn login(header: Option<&str>, token: &str) -> Option<String> {
    let value = header?.trim();
    let encoded = value.get(..6).filter(|p| p.eq_ignore_ascii_case("Basic ")).map(|_| value[6..].trim())?;
    let text = String::from_utf8(unbase64(encoded)?).ok()?;
    let (id, given) = text.split_once(':')?;
    same_secret(given.as_bytes(), token.as_bytes()).then(|| id.to_string())
}

/// Compared without stopping at the first difference.
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut have) = (0u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    Some(out)
}

/// Answer and, unless `keep`, close. `extra` is whole header lines.
fn reply(mut client: &TcpStream, code: u16, reason: &str, text: &str, extra: &str, keep: bool) {
    let close = if keep { "" } else { "Connection: close\r\n" };
    let answer = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n{extra}{close}\r\n{text}",
        text.len()
    );
    drop(client.write_all(answer.as_bytes()));
}

/// After an early answer, read what the client still sends for a moment, so that closing does not
/// reset the connection under the answer.
fn finish(mut client: &TcpStream) {
    drop(client.shutdown(Shutdown::Write));
    drop(client.set_read_timeout(Some(Duration::from_millis(500))));
    let (mut buf, mut total) = ([0u8; 4096], 0);
    while total < 65536 {
        match client.read(&mut buf) {
            Ok(n) if n > 0 => total += n,
            _ => break,
        }
    }
}

fn refuse(client: &TcpStream, code: u16, reason: &str, text: &str) {
    reply(client, code, reason, &format!("wisp: {text}"), "", false);
    finish(client);
}

fn handle(shared: &Shared, client: TcpStream) {
    drop(client.set_nodelay(true));
    let mut asked = 0;
    let (head, id) = loop {
        drop(client.set_read_timeout(Some(SETUP)));
        let Some(raw) = read_head(&client) else { return };
        let Some(head) = Head::parse(&raw) else { return refuse(&client, 400, "Bad Request", "not an HTTP proxy request") };
        if let Some(id) = login(head.header("proxy-authorization"), &shared.token) {
            break (head, id);
        }
        // A tunnel request has no body, so the client may log in on the same connection.
        let again = head.method.eq_ignore_ascii_case("CONNECT") && asked + 1 < ASKS;
        asked += 1;
        reply(&client, 407, "Proxy Authentication Required", "wisp: login needed", "Proxy-Authenticate: Basic realm=\"wisp\"\r\n", again);
        if !again {
            return finish(&client);
        }
    };
    let Some(route) = shared.routes.read().unwrap().get(&id).cloned() else {
        return refuse(&client, 403, "Forbidden", "unknown profile");
    };
    let (host, port, first) = match classify(&head) {
        Request::Bad(why) => return refuse(&client, 400, "Bad Request", why),
        Request::Tunnel { host, port } => (host, port, None),
        Request::Plain { host, port, head } => (host, port, Some(head)),
    };
    if port == shared.port && matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        return refuse(&client, 403, "Forbidden", "the relay does not relay to itself");
    }
    let counter = shared.traffic.counter(&id, &host);
    let upstream = match dial(&route, &host, port) {
        Ok(upstream) => upstream,
        Err(why) => return refuse(&client, 502, "Bad Gateway", &why), // never a direct connection instead
    };
    match first {
        None => reply_connected(&client),
        Some(head) => {
            counter.add(head.len() as u64);
            if (&upstream).write_all(&head).is_err() {
                return;
            }
        }
    }
    drop(client.set_read_timeout(None));
    pump(client, upstream, &counter);
}

fn reply_connected(mut client: &TcpStream) {
    drop(client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n"));
}

/// A connection to `host:port` the way the profile's route says: direct, or through its proxy.
/// A proxy that is set but does not work is an error, never a reason to go direct.
fn dial(route: &Proxy, host: &str, port: u16) -> Result<TcpStream, String> {
    let stream = if route.kind == Kind::None {
        network::dial(host, port, SETUP).map_err(|_| "Could not connect to the site.".to_string())?
    } else {
        network::tunnel(route, host, port, SETUP)?
    };
    drop(stream.set_nodelay(true));
    Ok(stream)
}

/// Move bytes both ways until both sides are done, counting each chunk. This thread carries
/// client to site; one more carries site to client.
fn pump(client: TcpStream, upstream: TcpStream, counter: &Counter) {
    let (client, upstream) = (Arc::new(client), Arc::new(upstream));
    let down = {
        let (client, upstream, counter) = (client.clone(), upstream.clone(), counter.clone());
        thread::Builder::new().stack_size(PUMP_STACK).spawn(move || copy(&upstream, &client, &counter))
    };
    copy(&client, &upstream, counter);
    if let Ok(down) = down {
        drop(down.join());
    } else {
        drop(upstream.shutdown(Shutdown::Both)); // no thread for the other way: end it all
    }
}

/// Copy `from` to `to` until `from` ends. A clean end closes `to`'s writing side and gives the
/// other direction `HALF_CLOSED` of quiet before it too is closed; a failure closes both sockets.
fn copy(from: &TcpStream, to: &TcpStream, counter: &Counter) {
    let (mut source, mut sink) = (from, to);
    let mut buf = vec![0u8; CHUNK];
    loop {
        match source.read(&mut buf) {
            Ok(0) => {
                drop(to.shutdown(Shutdown::Write));
                drop(to.set_read_timeout(Some(HALF_CLOSED)));
                return;
            }
            Ok(n) => {
                counter.add(n as u64);
                if sink.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    drop(from.shutdown(Shutdown::Both));
    drop(to.shutdown(Shutdown::Both));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        net::{Ipv4Addr, SocketAddr},
        sync::{Mutex, atomic::AtomicU32},
        time::Instant,
    };

    const ID: &str = "00112233445566778899aabbccddeeff";

    fn setup() -> (Arc<Traffic>, Relay) {
        let traffic = Traffic::new();
        let relay = Relay::start(traffic.clone()).unwrap();
        relay.register(ID, Proxy::default());
        (traffic, relay)
    }

    fn eventually(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// A server that echoes every byte back, on a thread per connection; counts the connections.
    fn echo() -> (u16, Arc<AtomicU32>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, seen) = (listener.local_addr().unwrap().port(), Arc::new(AtomicU32::new(0)));
        let count = seen.clone();
        thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                count.fetch_add(1, Relaxed);
                thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    while let Ok(n @ 1..) = s.read(&mut buf) {
                        if s.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        (port, seen)
    }

    fn basic(user: &str, pass: &str) -> String {
        format!("Proxy-Authorization: Basic {}\r\n", network::base64(format!("{user}:{pass}").as_bytes()))
    }

    fn status(head: &[u8]) -> u16 {
        String::from_utf8_lossy(head).split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
    }

    /// Send a CONNECT to the relay with this login header line (or none) and read its answer's code.
    fn connect(relay: &Relay, login: &str, target: &str) -> (TcpStream, u16) {
        let mut s = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(s, "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{login}\r\n").unwrap();
        let code = status(&read_head(&s).unwrap_or_default());
        (s, code)
    }

    fn login_of(relay: &Relay) -> String {
        let e = relay.endpoint(ID);
        basic(&e.user, &e.pass)
    }

    fn proxy(kind: Kind, port: u16, user: &str, pass: &str) -> Proxy {
        Proxy { kind, host: "127.0.0.1".into(), port, user: user.into(), pass: pass.into() }
    }

    fn closed_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    /// An upstream proxy on loopback: wants `login` if given, notes every target asked for, and
    /// tunnels to it. `Kind::Http` or `Kind::Socks5`.
    fn upstream(kind: Kind, login: Option<(&'static str, &'static str)>) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, asked) = (listener.local_addr().unwrap().port(), Arc::new(Mutex::new(Vec::new())));
        let log = asked.clone();
        thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let log = log.clone();
                thread::spawn(move || drop(serve_upstream(client, kind, login, &log)));
            }
        });
        (port, asked)
    }

    fn serve_upstream(mut c: TcpStream, kind: Kind, login: Option<(&str, &str)>, log: &Mutex<Vec<String>>) -> io::Result<()> {
        let target = if kind == Kind::Http {
            let head = String::from_utf8_lossy(&read_head(&c).ok_or(io::ErrorKind::UnexpectedEof)?).into_owned();
            let target = head.split_whitespace().nth(1).unwrap_or("").to_string();
            let sent = head.lines().find_map(|l| l.strip_prefix("Proxy-Authorization: Basic ")).map(str::to_string);
            let wanted = login.map(|(u, p)| network::base64(format!("{u}:{p}").as_bytes()));
            if wanted.is_some() && wanted != sent {
                return c.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
            }
            c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
            target
        } else {
            let mut hello = [0u8; 2];
            c.read_exact(&mut hello)?;
            c.read_exact(&mut vec![0u8; hello[1] as usize])?;
            if let Some((user, pass)) = login {
                c.write_all(&[5, 2])?;
                let mut head = [0u8; 2];
                c.read_exact(&mut head)?;
                let mut name = vec![0u8; head[1] as usize];
                c.read_exact(&mut name)?;
                let mut len = [0u8];
                c.read_exact(&mut len)?;
                let mut word = vec![0u8; len[0] as usize];
                c.read_exact(&mut word)?;
                let ok = name == user.as_bytes() && word == pass.as_bytes();
                c.write_all(&[1, u8::from(!ok)])?;
                if !ok {
                    return Ok(());
                }
            } else {
                c.write_all(&[5, 0])?;
            }
            let mut ask = [0u8; 4];
            c.read_exact(&mut ask)?;
            let host = match ask[3] {
                1 => {
                    let mut ip = [0u8; 4];
                    c.read_exact(&mut ip)?;
                    Ipv4Addr::from(ip).to_string()
                }
                _ => {
                    let mut len = [0u8];
                    c.read_exact(&mut len)?;
                    let mut name = vec![0u8; len[0] as usize];
                    c.read_exact(&mut name)?;
                    String::from_utf8_lossy(&name).into_owned()
                }
            };
            let mut port = [0u8; 2];
            c.read_exact(&mut port)?;
            // The bound address is a name here, to prove that the relay reads an answer of any shape.
            c.write_all(&[5, 0, 0, 3, 4, b'h', b'o', b's', b't', 0, 80])?;
            format!("{host}:{}", u16::from_be_bytes(port))
        };
        log.lock().unwrap().push(target.clone());
        let site = TcpStream::connect(target.parse::<SocketAddr>().map_err(io::Error::other)?)?;
        let (mut a, mut b) = (c.try_clone()?, site.try_clone()?);
        let copy_up = thread::spawn(move || drop(io::copy(&mut a, &mut b)));
        drop(io::copy(&mut &site, &mut c));
        drop(copy_up);
        Ok(())
    }

    #[test]
    fn it_counts_both_directions_on_the_wire() {
        let (traffic, relay) = setup();
        let (port, _) = echo();
        let (mut s, code) = connect(&relay, &login_of(&relay), &format!("127.0.0.1:{port}"));
        assert_eq!(code, 200);
        s.write_all(&[7u8; 1000]).unwrap();
        s.read_exact(&mut [0u8; 1000]).unwrap(); // the echo is counted before it is delivered
        assert_eq!(traffic.session(ID), 2000, "1000 out and 1000 back");
        assert_eq!(traffic.top(ID, 5), vec![("127.0.0.1".to_string(), 2000)]);
        assert_eq!(traffic.session_all(), 2000);
        s.write_all(&[1u8; 500]).unwrap();
        s.read_exact(&mut [0u8; 500]).unwrap();
        assert_eq!(traffic.session(ID), 3000);
    }

    #[test]
    fn a_big_transfer_is_counted_to_the_byte() {
        let (traffic, relay) = setup();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        const SIZE: usize = 5_000_000;
        thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.write_all(&vec![9u8; SIZE]).unwrap();
        });
        let (mut s, code) = connect(&relay, &login_of(&relay), &format!("127.0.0.1:{port}"));
        assert_eq!(code, 200);
        let mut got = Vec::new();
        s.read_to_end(&mut got).unwrap();
        assert_eq!(got.len(), SIZE);
        assert_eq!(traffic.session(ID), SIZE as u64);
    }

    #[test]
    fn no_login_or_a_wrong_one_gets_407_and_nothing_is_dialled() {
        let (traffic, relay) = setup();
        let (port, seen) = echo();
        let target = format!("127.0.0.1:{port}");
        let e = relay.endpoint(ID);
        for (what, login) in [
            ("none", String::new()),
            ("wrong token", basic(ID, "not-the-token")),
            ("no token", basic(ID, "")),
            ("token as user", basic(&e.pass, ID)),
            ("not Basic", "Proxy-Authorization: Bearer abc\r\n".to_string()),
            ("not base64", "Proxy-Authorization: Basic !!!\r\n".to_string()),
            ("no colon", format!("Proxy-Authorization: Basic {}\r\n", network::base64(b"nocolon"))),
            ("unknown profile and wrong token", basic("ffffffffffffffffffffffffffffffff", "nope")),
        ] {
            let (_, code) = connect(&relay, &login, &target);
            assert_eq!(code, 407, "{what}");
        }
        assert_eq!(seen.load(Relaxed), 0, "no connection reached the target");
        assert_eq!(traffic.session_all(), 0);
    }

    #[test]
    fn a_client_may_log_in_on_the_connection_that_was_turned_down() {
        let (_, relay) = setup();
        let (port, _) = echo();
        let target = format!("127.0.0.1:{port}");
        let mut s = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(s, "CONNECT {target} HTTP/1.1\r\n\r\n").unwrap();
        let first = read_head(&s).unwrap();
        assert_eq!(status(&first), 407);
        assert!(String::from_utf8_lossy(&first).contains("Proxy-Authenticate: Basic"), "it says how to log in");
        let mut skip = [0u8; "wisp: login needed".len()];
        s.read_exact(&mut skip).unwrap(); // the 407's body, then the second try on the same connection
        write!(s, "CONNECT {target} HTTP/1.1\r\n{}\r\n", login_of(&relay)).unwrap();
        assert_eq!(status(&read_head(&s).unwrap()), 200);
        s.write_all(b"hi").unwrap();
        let mut back = [0u8; 2];
        s.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"hi");
    }

    #[test]
    fn a_client_that_never_logs_in_is_cut_off() {
        let (_, relay) = setup();
        let mut s = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut answers = 0;
        for _ in 0..10 {
            if write!(s, "CONNECT 127.0.0.1:9 HTTP/1.1\r\n\r\n").is_err() || read_head(&s).is_none() {
                break;
            }
            answers += 1;
            drop(s.read_exact(&mut [0u8; 18]));
        }
        assert!((1..=ASKS).contains(&answers), "{answers} answers");
        eventually("the connection to close", || relay.open() == 0);
    }

    #[test]
    fn the_right_token_with_an_unknown_profile_is_refused() {
        let (traffic, relay) = setup();
        let (port, seen) = echo();
        let target = format!("127.0.0.1:{port}");
        let e = relay.endpoint("ffffffffffffffffffffffffffffffff");
        assert_eq!(connect(&relay, &basic(&e.user, &e.pass), &target).1, 403);
        relay.unregister(ID);
        assert_eq!(connect(&relay, &login_of(&relay), &target).1, 403, "a deleted profile is refused");
        assert_eq!(seen.load(Relaxed), 0);
        assert_eq!(traffic.session_all(), 0);
    }

    #[test]
    fn bad_requests_are_refused() {
        let (_, relay) = setup();
        let login = login_of(&relay);
        for (what, request) in [
            ("origin form", format!("GET /index.html HTTP/1.1\r\nHost: x\r\n{login}\r\n")),
            ("https absolute", format!("GET https://example.com/ HTTP/1.1\r\n{login}\r\n")),
            ("connect without a port", format!("CONNECT example.com HTTP/1.1\r\n{login}\r\n")),
            ("connect with a bad host", format!("CONNECT exa/mple:1 HTTP/1.1\r\n{login}\r\n")),
            ("port zero", format!("CONNECT example.com:0 HTTP/1.1\r\n{login}\r\n")),
            ("login in the address", format!("GET http://u:p@example.com/ HTTP/1.1\r\n{login}\r\n")),
            ("not http at all", "hello there\r\n\r\n".to_string()),
        ] {
            let mut s = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            s.write_all(request.as_bytes()).unwrap();
            assert_eq!(status(&read_head(&s).unwrap_or_default()), 400, "{what}");
        }
    }

    #[test]
    fn a_profile_whose_proxy_is_down_loads_nothing_and_never_goes_direct() {
        let (traffic, relay) = setup();
        let (port, seen) = echo();
        let target = format!("127.0.0.1:{port}");
        let (refusing, asked) = upstream(Kind::Http, Some(("u", "right")));
        let (socks_refusing, socks_asked) = upstream(Kind::Socks5, Some(("u", "right")));
        for (what, down) in [
            ("nobody listens (http)", proxy(Kind::Http, closed_port(), "", "")),
            ("nobody listens (socks5)", proxy(Kind::Socks5, closed_port(), "", "")),
            ("wrong login (http)", proxy(Kind::Http, refusing, "u", "wrong")),
            ("wrong login (socks5)", proxy(Kind::Socks5, socks_refusing, "u", "wrong")),
            ("set but incomplete", Proxy { kind: Kind::Http, ..Proxy::default() }),
        ] {
            relay.register(ID, down);
            let (mut s, code) = connect(&relay, &login_of(&relay), &target);
            assert_eq!(code, 502, "{what}");
            let mut body = String::new();
            drop(s.read_to_string(&mut body));
            assert!(body.starts_with("wisp: "), "{what}: {body}");
            assert!(!body.contains("wrong") && !body.contains(&target), "{what}: the answer repeats a login or a host: {body}");
        }
        // The plain-request form is closed as well.
        relay.register(ID, proxy(Kind::Http, closed_port(), "", ""));
        let mut s = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        write!(s, "GET http://127.0.0.1:{port}/ HTTP/1.1\r\n{}\r\n", login_of(&relay)).unwrap();
        assert_eq!(status(&read_head(&s).unwrap()), 502);
        assert_eq!(seen.load(Relaxed), 0, "the target was never reached directly");
        assert!(asked.lock().unwrap().is_empty() && socks_asked.lock().unwrap().is_empty(), "a wrong login tunnels nothing");
        assert_eq!(traffic.session_all(), 0);
        eventually("the connections to close", || relay.open() == 0);
    }

    #[test]
    fn it_goes_through_the_profiles_own_upstream_with_its_login() {
        let (traffic, relay) = setup();
        let (port, seen) = echo();
        let target = format!("127.0.0.1:{port}");
        for kind in [Kind::Http, Kind::Socks5] {
            let (up, asked) = upstream(kind, Some(("wisp-user", "wisp-pass")));
            relay.register(ID, proxy(kind, up, "wisp-user", "wisp-pass"));
            let before = traffic.session(ID);
            let (mut s, code) = connect(&relay, &login_of(&relay), &target);
            assert_eq!(code, 200, "{kind:?}");
            s.write_all(&[3u8; 100]).unwrap();
            s.read_exact(&mut [0u8; 100]).unwrap();
            assert_eq!(traffic.session(ID) - before, 200, "{kind:?}: only the target's bytes are counted, not the proxy's answer");
            assert_eq!(*asked.lock().unwrap(), vec![target.clone()], "{kind:?}");
        }
        assert_eq!(seen.load(Relaxed), 2);
        // Back to direct.
        relay.register(ID, Proxy::default());
        let (_, code) = connect(&relay, &login_of(&relay), &target);
        assert_eq!(code, 200);
    }

    #[test]
    fn an_absolute_http_request_becomes_a_request_to_the_site() {
        let (traffic, relay) = setup();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(String::new()));
        let log = seen.clone();
        thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            *log.lock().unwrap() = String::from_utf8_lossy(&read_head(&s).unwrap()).into_owned();
            drop(s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi"));
        });
        let mut s = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            s,
            "GET http://127.0.0.1:{port}/x?y=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: */*\r\n{}Proxy-Connection: keep-alive\r\n\r\n",
            login_of(&relay)
        )
        .unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.ends_with("\r\n\r\nhi"), "{answer:?}");
        let head = seen.lock().unwrap().clone();
        assert!(head.starts_with("GET /x?y=1 HTTP/1.1\r\n"), "{head:?}");
        assert!(head.contains("Accept: */*") && head.contains("Connection: close"), "{head:?}");
        let lower = head.to_lowercase();
        assert!(!lower.contains("proxy-") && !lower.contains(&relay.endpoint(ID).pass), "the relay's login went on: {head:?}");
        assert_eq!(traffic.session(ID), (head.len() + answer.len()) as u64, "what was sent and what came back");
        assert_eq!(traffic.top(ID, 3).len(), 1);
    }

    #[test]
    fn half_closing_does_not_lose_the_answer() {
        let (_, relay) = setup();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut all = Vec::new();
            drop(s.read_to_end(&mut all)); // until the client is done sending
            drop(s.write_all(format!("got {}", all.len()).as_bytes()));
        });
        let (mut s, code) = connect(&relay, &login_of(&relay), &format!("127.0.0.1:{port}"));
        assert_eq!(code, 200);
        s.write_all(&[1u8; 321]).unwrap();
        s.shutdown(Shutdown::Write).unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "got 321");
        eventually("the connection to be forgotten", || relay.open() == 0);
    }

    #[test]
    fn it_does_not_relay_to_itself() {
        let (_, relay) = setup();
        assert_eq!(connect(&relay, &login_of(&relay), &format!("127.0.0.1:{}", relay.port())).1, 403);
        assert_eq!(connect(&relay, &login_of(&relay), &format!("[::1]:{}", relay.port())).1, 403);
    }

    #[test]
    fn two_profiles_are_counted_apart() {
        let (traffic, relay) = setup();
        let other = "ffeeddccbbaa99887766554433221100";
        relay.register(other, Proxy::default());
        let (port, _) = echo();
        let target = format!("127.0.0.1:{port}");
        let e = relay.endpoint(other);
        let (mut a, _) = connect(&relay, &login_of(&relay), &target);
        let (mut b, _) = connect(&relay, &basic(&e.user, &e.pass), &target);
        a.write_all(&[0u8; 10]).unwrap();
        b.write_all(&[0u8; 300]).unwrap();
        a.read_exact(&mut [0u8; 10]).unwrap();
        b.read_exact(&mut [0u8; 300]).unwrap();
        assert_eq!((traffic.session(ID), traffic.session(other)), (20, 600));
    }

    #[test]
    fn hundreds_of_connections_stay_small_and_are_all_released() {
        let (traffic, relay) = setup();
        let (port, _) = echo();
        let target = format!("127.0.0.1:{port}");
        let login = login_of(&relay);
        let mut open: Vec<TcpStream> = (0..300)
            .map(|_| {
                let (s, code) = connect(&relay, &login, &target);
                assert_eq!(code, 200);
                s
            })
            .collect();
        for s in &mut open {
            s.write_all(b"x").unwrap();
        }
        for s in &mut open {
            s.read_exact(&mut [0u8; 1]).unwrap();
        }
        assert_eq!(relay.open(), 300);
        assert_eq!(traffic.session(ID), 600);
        drop(open);
        eventually("every connection to be released", || relay.open() == 0);
    }

    #[test]
    fn the_token_is_random_per_run_and_never_printed() {
        let (_, a) = setup();
        let (_, b) = setup();
        let (ea, eb) = (a.endpoint(ID), b.endpoint(ID));
        assert_eq!(ea.pass.len(), 64);
        assert!(ea.pass.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(ea.pass, eb.pass);
        assert_ne!(ea.port, eb.port);
        assert!(!format!("{ea:?}").contains(&ea.pass));
    }

    #[test]
    fn heads_hosts_and_logins_parse_strictly() {
        assert_eq!(split_host_port("example.com:443", None), Some(("example.com".into(), 443)));
        assert_eq!(split_host_port("example.com", Some(80)), Some(("example.com".into(), 80)));
        assert_eq!(split_host_port("example.com", None), None);
        assert_eq!(split_host_port("[2001:db8::1]:8443", None), Some(("2001:db8::1".into(), 8443)));
        assert_eq!(split_host_port("[::1]", Some(80)), Some(("::1".into(), 80)));
        for bad in ["", ":80", "a:b", "a:65536", "a:0", "a:1:2", "[::1", "[::1]x", "[::1]:", "a b:1", "a/b:1", "a@b:1"] {
            assert_eq!(split_host_port(bad, Some(80)), None, "{bad:?}");
        }
        assert_eq!(unbase64(&network::base64(b"id:secret")).as_deref(), Some(&b"id:secret"[..]));
        assert_eq!(unbase64(&network::base64(b"ab")).as_deref(), Some(&b"ab"[..]));
        assert_eq!(unbase64("a$b"), None);
        assert!(login(Some("Basic aWQ6dG9r"), "tok") == Some("id".into()) && login(Some("basic aWQ6dG9r"), "tok") == Some("id".into()));
        assert_eq!(login(Some("Basic aWQ6dG9r"), "other"), None);
        assert_eq!(login(None, "tok"), None);
        assert!(Head::parse(b"CONNECT a:1 HTTP/1.1\r\nHost: a:1\r\n\r\n").is_some());
        for bad in ["CONNECT a:1\r\n\r\n", "CONNECT a:1 HTTP/2\r\n\r\n", "A B C D\r\n\r\n", "CONNECT a:1 HTTP/1.1\r\nbroken\r\n\r\n", "\r\n\r\n"] {
            assert!(Head::parse(bad.as_bytes()).is_none(), "{bad:?}");
        }
    }
}
