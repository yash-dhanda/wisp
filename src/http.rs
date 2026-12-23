//! One HTTP request over a connection of wisp's own, for sharing a profile: a profile that has a
//! proxy sends its share through that proxy, with its login, or not at all. TLS is the system's.

use crate::network::{self, Proxy};
use std::{
    io::{self, Read, Write},
    time::{Duration, Instant},
};

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// How long the connection may take to open, and how long either side may stay silent after that.
const OPEN: Duration = Duration::from_secs(20);
const SILENT: Duration = Duration::from_secs(30);
/// The whole request, however slowly it moves.
const WHOLE: Duration = Duration::from_secs(180);

pub struct Request<'a> {
    pub method: &'a str,
    /// `https://host/path`; `http://127.0.0.1:port/path` is for tests.
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: &'a [u8],
    /// The largest answer to take.
    pub most: usize,
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

const BROKEN: &str = "The server's answer broke off. Try again.";

/// `proxy` off means direct: a caller with a profile gets it from `network::load_checked`.
pub fn send(proxy: &Proxy, r: &Request) -> Result<Reply, String> {
    let (tls, rest) = match r.url.split_once("://") {
        Some(("https", rest)) => (true, rest),
        Some(("http", rest)) => (false, rest),
        _ => return Err("bad address".to_string()),
    };
    let (at, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (host, port) = at.rsplit_once(':').and_then(|(h, p)| Some((h, p.parse().ok()?))).unwrap_or((at, if tls { 443 } else { 80 }));
    let start = Instant::now();
    let tcp = network::open(proxy, host, port, OPEN)?;
    tcp.set_read_timeout(Some(SILENT)).and_then(|()| tcp.set_write_timeout(Some(SILENT))).map_err(|e| e.to_string())?;
    let mut stream: Box<dyn Stream> = if tls {
        let tls = native_tls::TlsConnector::new().map_err(|e| format!("Secure connections do not work on this computer: {e}"))?;
        Box::new(tls.connect(host, tcp).map_err(|_| "The secure connection to the server failed.".to_string())?)
    } else {
        Box::new(tcp)
    };
    let mut head = format!("{} {} HTTP/1.1\r\nHost: {at}\r\nUser-Agent: wisp\r\nConnection: close\r\nContent-Length: {}\r\n", r.method, if path.is_empty() { "/" } else { path }, r.body.len());
    for (name, value) in r.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let lost = |e: io::Error| match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "The server did not answer in time.".to_string(),
        _ => "The connection to the server was lost.".to_string(),
    };
    stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(r.body)).and_then(|()| stream.flush()).map_err(lost)?;

    let (mut got, mut buf) = (Vec::new(), [0u8; 16 * 1024]);
    let most = r.most.saturating_add(64 * 1024); // room for the headers and chunk sizes
    loop {
        if let Some(reply) = parse(&got, false)? {
            return if reply.body.len() > r.most { Err("The server's answer is too big.".to_string()) } else { Ok(reply) };
        }
        if start.elapsed() > WHOLE {
            return Err("The server took too long.".to_string());
        }
        match stream.read(&mut buf) {
            Ok(0) => return parse(&got, true)?.ok_or_else(|| BROKEN.to_string()),
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            // Some servers just drop a TLS connection when they are done.
            Err(e) => return parse(&got, true)?.ok_or_else(|| lost(e)),
        }
        if got.len() > most {
            return Err("The server's answer is too big.".to_string());
        }
    }
}

/// The reply in `got`, or None while it is not all there. `ended`: nothing more will come.
fn parse(got: &[u8], ended: bool) -> Result<Option<Reply>, String> {
    let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") else { return Ok(None) };
    let head = String::from_utf8_lossy(&got[..end]);
    let body = &got[end + 4..];
    let mut lines = head.lines();
    let status = lines.next().and_then(|l| l.strip_prefix("HTTP/1.")?.split(' ').nth(1)?.parse().ok()).ok_or("The server's answer made no sense.")?;
    let header = |name: &str| head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(n, _)| n.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()));
    let done = |body: Vec<u8>| Ok(Some(Reply { status, body }));
    if status == 204 || status == 304 {
        return done(Vec::new());
    }
    if header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        let (mut out, mut rest) = (Vec::new(), body);
        loop {
            let Some(eol) = rest.windows(2).position(|w| w == b"\r\n") else { return Ok(None) };
            let size = std::str::from_utf8(&rest[..eol]).ok().and_then(|l| usize::from_str_radix(l.split(';').next()?.trim(), 16).ok()).ok_or("The server's answer made no sense.")?;
            if size == 0 {
                return done(out);
            }
            let Some(chunk) = size.checked_add(eol + 2).and_then(|to| rest.get(eol + 2..to)) else { return Ok(None) };
            out.extend_from_slice(chunk);
            rest = rest.get(eol + 2 + size + 2..).unwrap_or_default();
        }
    }
    match header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        Some(len) => body.get(..len).map_or(Ok(None), |b| done(b.to_vec())),
        None if ended => done(body.to_vec()),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};

    fn body(raw: &str, ended: bool) -> Option<(u16, String)> {
        parse(raw.as_bytes(), ended).unwrap().map(|r| (r.status, String::from_utf8(r.body).unwrap()))
    }

    #[test]
    fn answers_are_read_to_their_end() {
        let sized = "HTTP/1.1 201 Created\r\nContent-Length: 5\r\n\r\nhello";
        assert_eq!(body(sized, false), Some((201, "hello".into())));
        assert_eq!(body(&sized[..sized.len() - 1], true), None, "cut short");
        let chunked = "HTTP/1.1 200 OK\r\ntransfer-encoding: Chunked\r\n\r\n3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\n";
        assert_eq!(body(chunked, false), Some((200, "abcde".into())));
        assert_eq!(body(&chunked[..chunked.len() - 7], true), None);
        assert_eq!(body("HTTP/1.1 200 OK\r\n\r\nall", false), None);
        assert_eq!(body("HTTP/1.1 200 OK\r\n\r\nall", true), Some((200, "all".into())));
        assert_eq!(body("HTTP/1.1 204 No Content\r\n\r\n", false), Some((204, String::new())));
        assert!(parse(b"nonsense\r\n\r\n", true).is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nffffffffffffffff\r\n", true).is_ok_and(|r| r.is_none()));
    }

    #[test]
    fn a_request_arrives_whole() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api?x=1", server.local_addr().unwrap());
        let seen = thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            while !got.ends_with(b"BODY") {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
            String::from_utf8(got).unwrap()
        });
        let r = send(&Proxy::default(), &Request { method: "POST", url: &url, headers: &[("X-A", "b")], body: b"BODY", most: 2 }).unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, b"ok".as_slice()));
        let seen = seen.join().unwrap();
        assert!(seen.starts_with("POST /api?x=1 HTTP/1.1\r\n") && seen.contains("\r\nX-A: b\r\n") && seen.contains("\r\nContent-Length: 4\r\n"), "{seen}");
    }
}
