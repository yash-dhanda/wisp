//! macOS: also what a profile without a proxy goes through when the user chose a DNS service: its names are
//! looked up there (`Relay::admit_direct`), and it then connects straight to the site.
//!
//! Windows: the one proxy every proxied profile's browser is given. It listens on this PC only
//! (127.0.0.1) and passes each connection on to the proxy of the profile that opened it.
//!
//! Why: WebView2 takes its proxy once per browser process, and cannot log in to a SOCKS5 proxy at
//! all. Through the relay every proxied profile shares one browser process however many proxies
//! there are, a SOCKS5 login works, and changing a profile's proxy leaves its site data where it is.
//!
//! A profile is known by the login its webview gives the relay: a random token, new each time
//! wisp starts. No token, or one that belongs to no profile, gets 407 and nothing else, so other
//! programs on this PC cannot use the user's proxies. **Nothing here ever connects to a site
//! directly**: a proxy that fails is an error page, and so is a relay that is gone, since the
//! browser knows no other way out. (A member with a DNS service has no proxy, and goes direct by design.)
//!
//! No Windows calls, so it builds and is tested on every OS.

use crate::{
    dns::Doh,
    network::{self, Kind, Proxy},
    traffic::{Counter, Traffic},
};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

/// The user name in every login the relay is given; the token is the password.
pub const USER: &str = "wisp";
/// Remembers the port between runs: a browser process left over from the last run was started
/// with it, and WebView2 refuses to start the same folder with another.
const PORT_FILE: &str = ".relay_port";
const HEAD_MAX: usize = 64 * 1024;
const OPEN: Duration = Duration::from_secs(20);
/// How long a browser may take to say what it wants.
const ASK: Duration = Duration::from_secs(60);
/// Connections are many and simple; the default 1 MB of stack each is not needed.
const STACK: usize = 192 * 1024;

struct Member {
    proxy: Proxy,
    /// For one with no proxy: who finds the sites.
    doh: Option<Arc<Doh>>,
    /// Bytes both ways since wisp started.
    bytes: Arc<AtomicU64>,
    /// (macOS) No proxy and no DNS service: it is here only to be counted, and goes straight to the site.
    plain: bool,
    /// (macOS) Where its bytes are counted per site, and as whom.
    count: Option<(Arc<Traffic>, String)>,
    /// Why the last connection failed; None once one works.
    trouble: Option<String>,
    /// Both ends of every connection going on, each under a number of its own.
    open: HashMap<u64, TcpStream>,
}

impl Member {
    /// End every connection: they go through a proxy that is not this profile's any more. The browser
    /// keeps them for minutes and would send new pages down them.
    fn cut(&mut self) {
        for (_, socket) in self.open.drain() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

type Members = Arc<Mutex<HashMap<String, Member>>>;

/// A connection's place in its profile's `open`, given up when the connection ends.
struct Held<'a> {
    members: &'a Members,
    token: &'a str,
    browser: u64,
    upstream: u64,
}

impl Held<'_> {
    /// The upstream end too. False when the connection was cut while it was being made: nothing may be
    /// sent through it.
    fn add(&self, upstream: &TcpStream) -> io::Result<bool> {
        let socket = upstream.try_clone()?;
        let mut all = self.members.lock().unwrap();
        let Some(member) = all.get_mut(self.token).filter(|m| m.open.contains_key(&self.browser)) else { return Ok(false) };
        member.open.insert(self.upstream, socket);
        Ok(true)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Some(member) = self.members.lock().unwrap().get_mut(self.token) {
            member.open.remove(&self.browser);
            member.open.remove(&self.upstream);
        }
    }
}

pub struct Relay {
    port: u16,
    members: Members,
    /// Profile name to token.
    tokens: HashMap<String, String>,
    traffic: Option<Arc<Traffic>>,
}

impl Relay {
    pub fn start(root: &Path) -> io::Result<Relay> {
        let file = root.join(PORT_FILE);
        let last = fs::read_to_string(&file).ok().and_then(|p| p.trim().parse::<u16>().ok()).filter(|&p| p >= 1024);
        let listener = match last.map(|port| TcpListener::bind(("127.0.0.1", port))) {
            Some(Ok(listener)) => listener,
            _ => TcpListener::bind(("127.0.0.1", 0))?,
        };
        let port = listener.local_addr()?.port();
        let _ = fs::write(&file, port.to_string());
        let members = Members::default();
        let all = members.clone();
        thread::Builder::new().name("relay".into()).spawn(move || {
            for browser in listener.incoming() {
                let Ok(browser) = browser else {
                    thread::sleep(Duration::from_millis(50)); // out of sockets: do not spin
                    continue;
                };
                let all = all.clone();
                // A connection that gets no thread is dropped, which the browser shows as an error.
                let _ = thread::Builder::new().stack_size(STACK).spawn(move || drop(serve(browser, &all)));
            }
        })?;
        Ok(Relay { port, members, tokens: HashMap::new(), traffic: None })
    }

    /// This relay as the proxy to give `name`'s browser, with the login that means `name`.
    /// From now on its connections go through `proxy`, which must be on; those through another end.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn admit(&mut self, name: &str, proxy: &Proxy) -> Proxy {
        self.let_in(name, proxy, None, false)
    }

    /// (macOS) The same for a profile with no proxy and no DNS service, so that what it moves is counted.
    #[cfg(any(target_os = "macos", test))]
    pub fn admit_plain(&mut self, name: &str) -> Proxy {
        self.let_in(name, &Proxy::default(), None, true)
    }

    /// From the next `admit` on, bytes are also counted in `traffic`, under the name admitted.
    #[cfg(any(target_os = "macos", test))]
    pub fn count_in(&mut self, traffic: Arc<Traffic>) {
        self.traffic = Some(traffic);
    }

    /// The same for a profile with no proxy whose names `doh` looks up.
    pub fn admit_direct(&mut self, name: &str, doh: &Arc<Doh>) -> Proxy {
        self.let_in(name, &Proxy::default(), Some(doh.clone()), false)
    }

    fn let_in(&mut self, name: &str, proxy: &Proxy, doh: Option<Arc<Doh>>, plain: bool) -> Proxy {
        let count = self.traffic.clone().map(|t| (t, name.to_string()));
        let mut all = self.members.lock().unwrap();
        let token = self.tokens.entry(name.to_string()).or_insert_with(|| crate::share::new_key().iter().map(|b| format!("{b:02x}")).collect());
        match all.get_mut(token) {
            Some(member) => {
                if member.proxy != *proxy {
                    member.cut();
                }
                (member.proxy, member.trouble, member.doh, member.plain, member.count) = (proxy.clone(), None, doh, plain, count);
            }
            None => drop(all.insert(token.clone(), Member { proxy: proxy.clone(), doh, plain, count, bytes: Arc::default(), trouble: None, open: HashMap::new() })),
        }
        Proxy { kind: Kind::Http, host: "127.0.0.1".into(), port: self.port, user: USER.into(), pass: token.clone() }
    }

    /// `name` is gone, or has no proxy any more: its token opens nothing from here on, and what it had
    /// open ends.
    pub fn dismiss(&mut self, name: &str) {
        if let Some(token) = self.tokens.remove(name)
            && let Some(mut member) = self.members.lock().unwrap().remove(&token)
        {
            member.cut();
        }
    }

    /// What went through `name`'s proxy since wisp started, in bytes.
    pub fn bytes(&self, name: &str) -> u64 {
        self.of(name, |m| m.bytes.load(Ordering::Relaxed)).unwrap_or(0)
    }

    /// Why `name`'s proxy is not working right now.
    pub fn trouble(&self, name: &str) -> Option<String> {
        self.of(name, |m| m.trouble.clone()).flatten()
    }

    fn of<R>(&self, name: &str, read: impl FnOnce(&Member) -> R) -> Option<R> {
        self.members.lock().unwrap().get(self.tokens.get(name)?).map(read)
    }
}

/// One request head: up to and including the empty line, read byte by byte so that what follows
/// stays in the socket.
fn head(from: &mut TcpStream) -> io::Result<String> {
    let (mut got, mut byte) = (Vec::with_capacity(1024), [0u8; 1]);
    while !got.ends_with(b"\r\n\r\n") {
        if got.len() >= HEAD_MAX {
            return Err(io::ErrorKind::InvalidData.into());
        }
        from.read_exact(&mut byte)?;
        got.push(byte[0]);
    }
    String::from_utf8(got).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn refuse(mut browser: TcpStream, status: &str, more: &str) -> io::Result<()> {
    browser.write_all(format!("HTTP/1.1 {status}\r\n{more}Content-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())?;
    let _ = browser.shutdown(Shutdown::Write);
    Ok(())
}

/// A connection to `host`, through `proxy` if there is one. Without one the DNS service finds it, and a
/// service that fails is an error: never the system's DNS instead.
fn dial(proxy: &Proxy, doh: Option<&Doh>, plain: bool, host: &str, port: u16) -> Result<TcpStream, String> {
    if plain && proxy.kind == Kind::None && doh.is_none() {
        return network::open(proxy, host, port, OPEN);
    }
    let Some(doh) = doh.filter(|_| proxy.kind == Kind::None) else {
        return if proxy.kind == Kind::None { Err("no way out".to_string()) } else { network::open(proxy, host, port, OPEN) };
    };
    let mut why = "Could not find the site.".to_string();
    for ip in doh.lookup(host)? {
        match network::open(proxy, &ip.to_string(), port, OPEN) {
            Ok(stream) => return Ok(stream),
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// `host:port` or `[v6]:port`.
fn target(at: &str, default: Option<u16>) -> Option<(String, u16)> {
    let (host, port) = match at.strip_prefix('[') {
        Some(rest) => {
            let (host, port) = rest.split_once(']')?;
            (host, port.strip_prefix(':'))
        }
        None => at.rsplit_once(':').map_or((at, None), |(h, p)| (h, Some(p))),
    };
    let port = match port {
        Some(port) => port.parse().ok()?,
        None => default?,
    };
    (!host.is_empty() && port != 0).then(|| (host.to_string(), port))
}

fn serve(mut browser: TcpStream, members: &Members) -> io::Result<()> {
    let _ = browser.set_nodelay(true);
    browser.set_read_timeout(Some(ASK))?;
    let asked = head(&mut browser)?;
    let mut lines = asked.split("\r\n");
    let mut words = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(what), Some(version)) = (words.next(), words.next(), words.next()) else {
        return refuse(browser, "400 Bad Request", "");
    };
    let headers: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    let is = |line: &str, name: &str| line.split_once(':').is_some_and(|(n, _)| n.trim().eq_ignore_ascii_case(name));
    let login = headers.iter().find(|l| is(l, "proxy-authorization")).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim());
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let place = NEXT.fetch_add(2, Ordering::Relaxed);
    let socket = browser.try_clone()?;
    let member = login.and_then(|login| {
        let mut all = members.lock().unwrap();
        let (token, m) = all.iter_mut().find(|(token, _)| network::basic(USER, token) == login)?;
        // In the same moment as its proxy is read: a change of proxy from here on ends this connection.
        m.open.insert(place, socket);
        Some((token.clone(), m.proxy.clone(), m.doh.clone(), m.plain, m.count.clone(), m.bytes.clone()))
    });
    let Some((token, proxy, doh, plain, count, bytes)) = member else {
        return refuse(browser, "407 Proxy Authentication Required", "Proxy-Authenticate: Basic realm=\"wisp\"\r\n");
    };
    let held = Held { members, token: &token, browser: place, upstream: place + 1 };
    let note = |trouble: Option<String>| {
        if let Some(m) = members.lock().unwrap().get_mut(&token).filter(|m| m.proxy == proxy) {
            m.trouble = trouble;
        }
    };
    browser.set_read_timeout(None)?;
    let tally = |host: &str| Tally { all: bytes.clone(), site: count.as_ref().map(|(t, who)| t.counter(who, host)) };

    if method == "CONNECT" {
        let Some((host, port)) = target(what, None) else { return refuse(browser, "400 Bad Request", "") };
        return match dial(&proxy, doh.as_deref(), plain, &host, port) {
            Ok(upstream) => {
                if !held.add(&upstream)? {
                    return Ok(());
                }
                note(None);
                browser.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
                join(browser, upstream, &tally(&host))
            }
            Err(why) => {
                note(Some(why));
                refuse(browser, "502 Bad Gateway", "")
            }
        };
    }

    // A plain http:// page: "GET http://host/path". One request per connection, so the next one,
    // which may be for another host, is read here again and not passed on blindly.
    let Some(rest) = what.strip_prefix("http://") else { return refuse(browser, "400 Bad Request", "") };
    let (at, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let Some((host, port)) = target(at, Some(80)) else { return refuse(browser, "400 Bad Request", "") };
    let mut ask = match proxy.kind {
        Kind::Http => format!("{method} {what} {version}\r\n"),
        _ => format!("{method} {}{path} {version}\r\n", if path.starts_with('/') { "" } else { "/" }),
    };
    for line in headers.iter().filter(|l| !["proxy-authorization", "proxy-connection", "connection", "keep-alive"].iter().any(|n| is(l, n))) {
        ask.push_str(line);
        ask.push_str("\r\n");
    }
    if proxy.kind == Kind::Http && !(proxy.user.is_empty() && proxy.pass.is_empty()) {
        ask.push_str(&format!("Proxy-Authorization: {}\r\n", network::basic(&proxy.user, &proxy.pass)));
    }
    ask.push_str("Connection: close\r\n\r\n");
    let opened = match proxy.kind {
        Kind::Http => network::reach(&proxy, OPEN),
        _ => dial(&proxy, doh.as_deref(), plain, &host, port),
    };
    let mut upstream = match opened {
        Ok(upstream) => upstream,
        Err(why) => {
            note(Some(why));
            return refuse(browser, "502 Bad Gateway", "");
        }
    };
    if !held.add(&upstream)? {
        return Ok(());
    }
    upstream.write_all(ask.as_bytes())?;
    let bytes = tally(&host);
    bytes.add(ask.len() as u64);
    // The request's body goes up while the answer comes down, and nothing after it: a next request has the
    // relay's login in it.
    let length = headers.iter().find(|l| is(l, "content-length")).and_then(|l| l.split_once(':')?.1.trim().parse().ok());
    let body = if headers.iter().any(|l| is(l, "transfer-encoding")) { u64::MAX } else { length.unwrap_or(0) };
    let (mut from, mut to, count) = (browser.try_clone()?, upstream.try_clone()?, bytes.clone());
    thread::Builder::new().stack_size(STACK).spawn(move || copy_first(body, &mut from, &mut to, &count))?;
    let passed = |line: &str| !line.is_empty() && !["connection", "proxy-connection", "keep-alive"].iter().any(|n| is(line, n));
    let mut answer = head(&mut upstream)?;
    // "100 Continue" and "103 Early Hints" come before the answer. (101 is one: the connection is another thing from there.)
    while answer.split(' ').nth(1).is_some_and(|code| code.len() == 3 && code.starts_with('1') && code != "101") {
        let early: String = answer.split("\r\n").filter(|l| passed(l)).flat_map(|l| [l, "\r\n"]).collect();
        browser.write_all(format!("{early}\r\n").as_bytes())?;
        answer = head(&mut upstream)?;
    }
    if proxy.kind == Kind::Http && answer.split(' ').nth(1) == Some("407") {
        // The profile's own proxy says no to its login. Passed on, the browser would take it for
        // the relay's question and answer it with the token.
        note(Some("The proxy rejected the login.".to_string()));
        return refuse(browser, "502 Bad Gateway", "");
    }
    note(None);
    let mut out = String::with_capacity(answer.len() + 32);
    for line in answer.split("\r\n").filter(|l| passed(l)) {
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str("Connection: close\r\n\r\n");
    browser.write_all(out.as_bytes())?;
    copy(&mut upstream, &mut browser, &bytes);
    let _ = browser.shutdown(Shutdown::Both);
    let _ = upstream.shutdown(Shutdown::Both);
    Ok(())
}

/// Pass bytes both ways until both sides are done.
/// Where the bytes of one connection are counted.
#[derive(Clone, Default)]
struct Tally {
    all: Arc<AtomicU64>,
    site: Option<Counter>,
}

impl Tally {
    fn add(&self, n: u64) {
        self.all.fetch_add(n, Ordering::Relaxed);
        if let Some(site) = &self.site {
            site.add(n);
        }
    }
}

fn join(browser: TcpStream, upstream: TcpStream, bytes: &Tally) -> io::Result<()> {
    let (mut from, mut to, count) = (browser.try_clone()?, upstream.try_clone()?, bytes.clone());
    let up = thread::Builder::new().stack_size(STACK).spawn(move || copy(&mut from, &mut to, &count))?;
    let (mut from, mut to) = (upstream, browser);
    copy(&mut from, &mut to, bytes);
    let _ = up.join();
    Ok(())
}

/// Copy until `from` ends, then tell `to` so. A connection that breaks ends both directions.
fn copy(from: &mut TcpStream, to: &mut TcpStream, bytes: &Tally) {
    copy_first(u64::MAX, from, to, bytes);
}

/// The same, but only the first `left` bytes are passed on; what comes after them is dropped.
fn copy_first(mut left: u64, from: &mut TcpStream, to: &mut TcpStream, bytes: &Tally) {
    let mut buf = [0u8; 32 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) => {
                let _ = to.shutdown(Shutdown::Write);
                return;
            }
            Ok(_) if left == 0 => {}
            Ok(n) if to.write_all(&buf[..n.min(usize::try_from(left).unwrap_or(n))]).is_ok() => {
                let sent = left.min(n as u64);
                left -= sent;
                bytes.add(sent);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            _ => {
                let _ = to.shutdown(Shutdown::Both);
                let _ = from.shutdown(Shutdown::Both);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A site that answers every connection with what it was sent, head first.
    fn site() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                thread::spawn(move || {
                    let head = head(&mut s).unwrap_or_default();
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nContent-Length: {}\r\n\r\n{head}", head.len()).as_bytes());
                });
            }
        });
        port
    }

    /// A proxy that wants `user`:`pass` and really connects. `log` gets each target it was asked for.
    fn upstream(kind: Kind, user: &'static str, pass: &'static str, log: Arc<Mutex<Vec<String>>>) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let log = log.clone();
                thread::spawn(move || -> io::Result<()> {
                    let to = if kind == Kind::Socks5 {
                        let mut b = [0u8; 2];
                        s.read_exact(&mut b)?;
                        let mut offers = vec![0u8; b[1].into()];
                        s.read_exact(&mut offers)?;
                        s.write_all(&[5, 2])?;
                        let mut field = |skip: usize| -> io::Result<String> {
                            let mut n = vec![0u8; skip + 1];
                            s.read_exact(&mut n)?;
                            let mut v = vec![0u8; n[skip].into()];
                            s.read_exact(&mut v)?;
                            Ok(String::from_utf8_lossy(&v).into_owned())
                        };
                        let good = field(1)? == user && field(0)? == pass;
                        s.write_all(&[1, u8::from(!good)])?;
                        if !good {
                            return Ok(());
                        }
                        let mut ask = [0u8; 10]; // version, connect, 0, IPv4, address, port
                        s.read_exact(&mut ask)?;
                        assert_eq!(ask[3], 1);
                        let port = u16::from_be_bytes([ask[8], ask[9]]);
                        let to = format!("127.0.0.1:{port}");
                        log.lock().unwrap().push(to.clone()); // before the answer: a test looks as soon as it has that
                        s.write_all(&[5, 0, 0, 3, 3, b'a', b'b', b'c', 0, 9])?; // an answer with a name in it
                        to
                    } else {
                        let head = head(&mut s)?;
                        if !head.contains(&format!("Proxy-Authorization: {}\r\n", network::basic(user, pass))) {
                            return s.write_all(b"HTTP/1.1 407 No\r\nProxy-Authenticate: Basic realm=\"up\"\r\n\r\n");
                        }
                        let what = head.split(' ').nth(1).unwrap().to_string();
                        log.lock().unwrap().push(what.clone());
                        if let Some(rest) = what.strip_prefix("http://") {
                            let mut site = TcpStream::connect(rest.split('/').next().unwrap())?;
                            site.write_all(head.as_bytes())?;
                            copy(&mut site, &mut s, &Tally::default());
                            return Ok(());
                        }
                        s.write_all(b"HTTP/1.1 200 OK\r\nX: y\r\n\r\n")?;
                        what
                    };
                    join(s, TcpStream::connect(to)?, &Arc::default())
                });
            }
        });
        Proxy { kind, host: "127.0.0.1".into(), port, user: user.into(), pass: pass.into() }
    }

    fn root(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("wisp-relay-{tag}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn talk(relay: &Proxy, ask: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", relay.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(ask.as_bytes()).unwrap();
        let mut got = String::new();
        s.read_to_string(&mut got).unwrap();
        got
    }

    fn login(p: &Proxy) -> String {
        format!("Proxy-Authorization: {}\r\n", network::basic(&p.user, &p.pass))
    }

    #[test]
    fn each_profile_goes_through_its_own_proxy_with_its_login() {
        let (site, root) = (site(), root("own"));
        let mut relay = Relay::start(&root).unwrap();
        for kind in [Kind::Socks5, Kind::Http] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let real = upstream(kind, "alice", "s3cret", log.clone());
            let name = kind.word();
            let mine = relay.admit(name, &real);
            assert_eq!((mine.kind, mine.host.as_str()), (Kind::Http, "127.0.0.1"));
            assert_eq!(network::open(&mine, "127.0.0.1", site, OPEN).map(drop), Ok(()), "the tunnel");
            let mut s = network::open(&mine, "127.0.0.1", site, OPEN).unwrap();
            s.write_all(b"GET /in HTTP/1.1\r\n\r\n").unwrap();
            let mut got = [0u8; 15];
            s.read_exact(&mut got).unwrap();
            assert_eq!(&got, b"HTTP/1.1 200 OK");
            drop(s);
            let page = talk(&mine, &format!("GET http://127.0.0.1:{site}/plain?q HTTP/1.1\r\nHost: x\r\n{}Cookie: a=b\r\nProxy-Connection: keep-alive\r\n\r\n", login(&mine)));
            assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.contains("Cookie: a=b\r\n") && page.contains("Connection: close\r\n\r\n"), "{page}");
            assert!(!page.contains(&mine.pass) && !page.contains("Connection: keep-alive") && !page.contains(&network::basic(USER, &mine.pass)), "{page}");
            if kind == Kind::Socks5 {
                assert!(page.contains("\r\nGET /plain?q HTTP/1.1\r\n") && !page.contains("Proxy-Authorization"), "{page}");
            }
            assert_eq!(log.lock().unwrap().len(), 3, "all three went through the proxy");
            assert!(relay.bytes(name) > 100);
            assert_eq!(relay.trouble(name), None);
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_proxy_that_fails_is_an_error_and_never_a_way_around() {
        let (site, root) = (site(), root("fail"));
        let mut relay = Relay::start(&root).unwrap();
        let connect = |p: &Proxy| talk(p, &format!("CONNECT 127.0.0.1:{site} HTTP/1.1\r\n{}\r\n", login(p)));
        let plain = |p: &Proxy| talk(p, &format!("GET http://127.0.0.1:{site}/ HTTP/1.1\r\n{}\r\n", login(p)));
        let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        for kind in [Kind::Socks5, Kind::Http] {
            let dead = relay.admit("dead", &Proxy { kind, host: "127.0.0.1".into(), port: gone, ..Proxy::default() });
            let real = upstream(kind, "alice", "right", Arc::default());
            let wrong = relay.admit("wrong", &Proxy { pass: "wrong".into(), ..real.clone() });
            for (name, p) in [("dead", &dead), ("wrong", &wrong)] {
                for got in [connect(p), plain(p)] {
                    assert!(got.starts_with("HTTP/1.1 502 ") && !got.contains("200 OK"), "{name} {kind:?}: {got}");
                }
                assert!(relay.trouble(name).is_some(), "{name}");
            }
            assert_eq!(relay.trouble("wrong").as_deref(), Some("The proxy rejected the login."));
            // The right login, set while the profile is open, works at once and clears the trouble.
            assert_eq!(relay.admit("wrong", &real), wrong, "the browser's login stays the same");
            assert!(plain(&wrong).starts_with("HTTP/1.1 200 "));
            assert_eq!(relay.trouble("wrong"), None);
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_request_s_body_goes_up_whole_and_nothing_after_it() {
        let root = root("body");
        let mut relay = Relay::start(&root).unwrap();
        let mine = relay.admit("a", &upstream(Kind::Socks5, "alice", "s3cret", Arc::default()));
        for (say, body) in [("Content-Length: 100000", "x".repeat(100_000)), ("Transfer-Encoding: chunked", format!("186a0\r\n{}\r\n0\r\n\r\n", "y".repeat(100_000)))] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let wanted = body.len();
            let site = thread::spawn(move || {
                let mut s = listener.incoming().next().unwrap().unwrap();
                head(&mut s).unwrap();
                let mut got = vec![0u8; wanted];
                s.read_exact(&mut got).unwrap();
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").unwrap();
                got
            });
            let mut s = TcpStream::connect(("127.0.0.1", mine.port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s.write_all(format!("POST http://127.0.0.1:{port}/up HTTP/1.1\r\nHost: x\r\n{say}\r\n{}\r\n{body}", login(&mine)).as_bytes()).unwrap();
            assert!(head(&mut s).unwrap().starts_with("HTTP/1.1 200 "), "{say}");
            assert!(site.join().unwrap() == body.as_bytes(), "{say}");
        }
        let _ = fs::remove_dir_all(root);
    }

    /// A site may send "100 Continue" or "103 Early Hints" before its answer. The answer behind it must end the
    /// connection too: on one that stays, the browser's next request would go to the site as it is, login and all.
    #[test]
    fn an_answer_after_early_hints_ends_the_connection_too() {
        let root = root("early");
        let mut relay = Relay::start(&root).unwrap();
        for kind in [Kind::Socks5, Kind::Http] {
            for early in ["HTTP/1.1 103 Early Hints\r\nLink: </a.css>; rel=preload\r\nConnection: keep-alive\r\n\r\n", "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\n\r\n"] {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                let heard = Arc::new(Mutex::new(String::new()));
                let hears = heard.clone();
                thread::spawn(move || {
                    let mut s = listener.incoming().next().unwrap().unwrap();
                    while let Ok(asked) = head(&mut s) {
                        hears.lock().unwrap().push_str(&asked);
                        let _ = s.write_all(format!("{early}HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nKeep-Alive: timeout=60\r\nContent-Length: 2\r\n\r\nhi").as_bytes());
                    }
                });
                let mine = relay.admit("a", &upstream(kind, "alice", "s3cret", Arc::default()));
                let mut s = TcpStream::connect(("127.0.0.1", mine.port)).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let ask = |path: &str| format!("GET http://127.0.0.1:{port}/{path} HTTP/1.1\r\nHost: x\r\n{}\r\n", login(&mine));
                s.write_all(ask("one").as_bytes()).unwrap();
                let mut last = head(&mut s).unwrap();
                while last.starts_with("HTTP/1.1 1") {
                    last = head(&mut s).unwrap();
                }
                assert!(last.starts_with("HTTP/1.1 200 ") && last.contains("Connection: close\r\n") && !last.to_lowercase().contains("keep-alive"), "{kind:?}: {last}");
                let _ = s.write_all(ask("two").as_bytes()); // what a browser would do on one that stays
                thread::sleep(Duration::from_millis(200));
                let heard = heard.lock().unwrap();
                assert!(heard.contains("/one ") && !heard.contains(&network::basic(USER, &mine.pass)), "{kind:?}: the site got the relay's login: {heard}");
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_change_of_proxy_ends_what_went_through_the_old_one() {
        let (site, root) = (site(), root("cut"));
        let mut relay = Relay::start(&root).unwrap();
        let (old, new) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let (first, second) = (upstream(Kind::Socks5, "alice", "1", old.clone()), upstream(Kind::Http, "alice", "2", new.clone()));
        let mine = relay.admit("a", &first);
        let other = relay.admit("b", &first);
        let tunnel = |p: &Proxy| {
            let s = network::open(p, "127.0.0.1", site, OPEN).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s
        };
        let ended = |mut s: TcpStream| match s.read(&mut [0u8; 1]) {
            Ok(n) => n == 0,
            Err(e) => !matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut),
        };
        let (idle, mut others) = (tunnel(&mine), tunnel(&other));
        assert_eq!(relay.admit("a", &first), mine);
        // Looked at without waiting: after a read that timed out, Windows says a socket is not to be used again.
        thread::sleep(Duration::from_millis(200));
        idle.set_nonblocking(true).unwrap();
        assert!(!ended(idle.try_clone().unwrap()), "opened again with the same proxy, nothing ends");
        idle.set_nonblocking(false).unwrap();
        assert_eq!(relay.admit("a", &second), mine);
        assert!(ended(idle), "the tunnel through the old proxy is over");
        others.write_all(b"GET /b HTTP/1.1\r\n\r\n").unwrap();
        let mut got = [0u8; 15];
        others.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"HTTP/1.1 200 OK", "another profile keeps its own");
        let last = tunnel(&mine);
        assert_eq!((old.lock().unwrap().len(), new.lock().unwrap().len()), (2, 1));
        relay.dismiss("a");
        assert!(ended(last), "and so is everything of a profile that is gone");
        // One whose proxy changes while the old one is still being asked never comes about.
        let slow = TcpListener::bind("127.0.0.1:0").unwrap();
        let mine = relay.admit("c", &Proxy { kind: Kind::Http, host: "127.0.0.1".into(), port: slow.local_addr().unwrap().port(), ..Proxy::default() });
        let asked = thread::spawn(move || talk(&mine, &format!("CONNECT 127.0.0.1:{site} HTTP/1.1\r\n{}\r\n", login(&mine))));
        let mut at_old = slow.accept().unwrap().0;
        head(&mut at_old).unwrap();
        relay.admit("c", &second);
        let _ = at_old.write_all(b"HTTP/1.1 200 OK\r\n\r\nfrom the old one");
        assert_eq!(asked.join().unwrap(), "");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_profile_with_a_dns_service_goes_direct_and_only_as_the_service_says() {
        let (site, root) = (site(), root("dns"));
        let mut relay = Relay::start(&root).unwrap();
        let mine = relay.admit_direct("a", &Arc::new(Doh::new(crate::dns::NOWHERE)));
        let ask = |host: &str| talk(&mine, &format!("GET http://{host}:{site}/x HTTP/1.1\r\n{}\r\n", login(&mine)));
        assert!(ask("127.0.0.1").starts_with("HTTP/1.1 200 "), "a number needs no service");
        // The service is not there: a name is not found, and the system is not asked instead.
        assert!(ask("localhost.example.com").starts_with("HTTP/1.1 502 "));
        assert!(relay.trouble("a").unwrap().starts_with("The DNS service"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn what_a_profile_moves_is_counted_by_site() {
        let (site, root) = (site(), root("count"));
        let mut relay = Relay::start(&root).unwrap();
        let traffic = Traffic::new();
        relay.count_in(traffic.clone());
        let mine = relay.admit_plain("store");
        assert!(talk(&mine, &format!("GET http://127.0.0.1:{site}/x HTTP/1.1\r\n{}\r\n", login(&mine))).starts_with("HTTP/1.1 200 "));
        assert!(traffic.session("store") > 0);
        assert_eq!(traffic.top("store", 5), [("127.0.0.1".to_string(), traffic.session("store"))]);
        assert_eq!(relay.bytes("store"), traffic.session("store"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn strangers_get_nothing() {
        let (site, root) = (site(), root("stranger"));
        let mut relay = Relay::start(&root).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let mine = relay.admit("a", &upstream(Kind::Http, "alice", "s", log.clone()));
        let other = relay.admit("b", &upstream(Kind::Http, "alice", "s", Arc::default()));
        assert_ne!(mine.pass, other.pass);
        for login in [String::new(), "Proxy-Authorization: Basic d2lzcDo=\r\n".to_string(), login(&Proxy { pass: "x".into(), ..mine.clone() })] {
            for ask in [format!("CONNECT 127.0.0.1:{site} HTTP/1.1\r\n{login}\r\n"), format!("GET http://127.0.0.1:{site}/ HTTP/1.1\r\n{login}\r\n")] {
                assert!(talk(&mine, &ask).starts_with("HTTP/1.1 407 "), "{ask}");
            }
        }
        for bad in ["GET / HTTP/1.1\r\n", "CONNECT nowhere HTTP/1.1\r\n", "GET ftp://x/ HTTP/1.1\r\n", "CONNECT :1 HTTP/1.1\r\n"] {
            assert!(talk(&mine, &format!("{bad}{}\r\n", login(&mine))).starts_with("HTTP/1.1 400 "), "{bad}");
        }
        relay.dismiss("a");
        assert!(talk(&mine, &format!("CONNECT 127.0.0.1:{site} HTTP/1.1\r\n{}\r\n", login(&mine))).starts_with("HTTP/1.1 407 "));
        assert!(log.lock().unwrap().is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_port_is_kept_and_targets_are_read() {
        let root = root("port");
        // A port of our own to remember, free again when the relay asks for it.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        fs::write(root.join(PORT_FILE), port.to_string()).unwrap();
        assert_eq!(Relay::start(&root).unwrap().port, port);
        assert_ne!(Relay::start(&root).unwrap().port, port, "taken: another one");
        assert_eq!(target("e.com:443", None), Some(("e.com".into(), 443)));
        assert_eq!(target("[::1]:8", None), Some(("::1".into(), 8)));
        assert_eq!(target("e.com", Some(80)), Some(("e.com".into(), 80)));
        for bad in ["e.com", ":1", "e.com:0", "e.com:x", "[::1", ""] {
            assert_eq!(target(bad, None), None, "{bad}");
        }
        let _ = fs::remove_dir_all(root);
    }
}
