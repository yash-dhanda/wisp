//! A whole profile in one sealed file, to hand to someone else: cookies, site storage, device look
//! and proxy. Whoever opens it is signed in as the sender, so it only ever leaves this computer
//! encrypted, and only when the user asks. Same format as Android's `Share.kt`; the flows around
//! it are in `sharing.rs`.
//!
//! Sealed: "WSP1", 12 random bytes (the nonce), then AES-256-GCM of the JSON with "WSP1" as extra
//! data. The key is new for every share and exists only in the link after `#`, a part no browser
//! sends to a server.
//!
//! Everything read here was written by someone else: each part is checked, and what does not fit is
//! dropped. Nothing here prints or logs a cookie.

use crate::{
    account::{b64, unb64},
    json::{self, Json},
    network::{self, Proxy},
    userscripts::js_string,
};
use aes_gcm::{
    Aes256Gcm, Key, Nonce,
    aead::{Aead, KeyInit, OsRng, Payload, rand_core::RngCore},
};
use std::collections::{BTreeMap, HashSet};

pub const LINK: &str = "https://browser.yashnas.xyz/p/#";
/// The largest sealed profile the server takes.
pub const MAX_BYTES: usize = 6 * 1024 * 1024;
pub const COOKIES_MAX: usize = 5000;
/// The most sites with saved data taken from a link: more than any wisp sends.
const SITES_TAKEN: usize = 500;
/// A cookie file is small: more than this is some other file.
const PASTE_MAX: usize = 16 * 1024 * 1024;
const MAGIC: &[u8] = b"WSP1";

/// `domain` has no leading dot; a `host_only` cookie goes to that host alone, others to its
/// subdomains too. `expires` is in seconds since 1970, 0 for a session cookie. `same_site` is
/// "lax", "strict", "none" or "".
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub expires: i64,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: &'static str,
}

/// Never the value: it is a login.
impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cookie({} for {}{})", self.name, self.domain, self.path)
    }
}

fn same_site(word: &str) -> &'static str {
    match word.trim().to_ascii_lowercase().as_str() {
        "lax" => "lax",
        "strict" => "strict",
        "none" | "no_restriction" => "none",
        _ => "",
    }
}

fn valid_host(host: &str) -> bool {
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    host.len() <= 253 && host.split('.').all(label)
}

impl Cookie {
    /// No control characters, and no `;` that would add attributes of its own.
    pub fn valid(&self) -> bool {
        let clean = |s: &str| s.chars().all(|c| c >= ' ' && c != '\u{7f}' && c != ';');
        let len = self.name.chars().count() + self.value.chars().count();
        (1..=4096).contains(&len)
            && clean(&self.name)
            && !self.name.contains('=')
            && clean(&self.value)
            && valid_host(&self.domain)
            && self.path.starts_with('/')
            && self.path.len() <= 1024
            && clean(&self.path)
    }

    /// What wry says about one of a webview's cookies. Not used on Windows (see `win::cookies`):
    /// this type drops the dot of `.example.com`, so a cookie of one host cannot be told from one
    /// for its subdomains too. All are taken as the latter, or a login would be lost on a subdomain.
    #[cfg(not(windows))]
    pub fn from_view(c: &wry::cookie::Cookie<'_>) -> Option<Cookie> {
        let domain = c.domain()?.to_ascii_lowercase();
        let secure = c.secure().unwrap_or(false);
        let cookie = Cookie {
            name: c.name().to_string(),
            value: c.value().to_string(),
            host_only: c.name().starts_with("__Host-") || domain.parse::<std::net::IpAddr>().is_ok(),
            domain,
            path: c.path().filter(|p| p.starts_with('/')).unwrap_or("/").to_string(),
            expires: c.expires_datetime().map_or(0, |t| t.unix_timestamp().max(0)),
            secure,
            http_only: c.http_only().unwrap_or(false),
            same_site: match c.same_site() {
                Some(wry::cookie::SameSite::Lax) => "lax",
                Some(wry::cookie::SameSite::Strict) => "strict",
                // "none" without "secure" is how a cookie that never said anything is reported.
                Some(wry::cookie::SameSite::None) if secure => "none",
                _ => "",
            },
        };
        cookie.valid().then_some(cookie)
    }

    /// The same for a webview to take in. Two dots, since the type drops one.
    #[cfg(not(windows))]
    pub fn to_view(&self) -> wry::cookie::Cookie<'static> {
        use wry::cookie::{Cookie as Out, SameSite, time::OffsetDateTime};
        let domain = if self.host_only { self.domain.clone() } else { format!("..{}", self.domain) };
        let mut out = Out::build((self.name.clone(), self.value.clone()))
            .domain(domain)
            .path(self.path.clone());
        // Said only when true: on macOS wry turns a "not secure" into "secure".
        if self.secure {
            out = out.secure(true);
        }
        if self.http_only {
            out = out.http_only(true);
        }
        if self.expires > 0
            && let Ok(at) = OffsetDateTime::from_unix_timestamp(self.expires.min(253_402_300_799))
        {
            out = out.expires(at);
        }
        out = match self.same_site {
            "lax" => out.same_site(SameSite::Lax),
            "strict" => out.same_site(SameSite::Strict),
            "none" => out.same_site(SameSite::None),
            _ => out,
        };
        out.build()
    }
}

/// Site storage (localStorage): an origin like "https://example.com", and its keys and values.
pub type Storage = Vec<(String, Vec<(String, String)>)>;

/// `http(s)://host[:port]`, all lowercase, nothing after it.
pub fn valid_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://")) else { return false };
    let (host, port) = rest.split_once(':').map_or((rest, None), |(h, p)| (h, Some(p)));
    valid_host(host) && port.is_none_or(|p| (1..=5).contains(&p.len()) && p.parse::<u16>().is_ok())
}

/// The origin of a web page's address.
pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let at = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let origin = format!("{}://{}", scheme.to_ascii_lowercase(), at.to_ascii_lowercase());
    valid_origin(&origin).then_some(origin)
}

/// The origins named in one of Chromium's Local Storage files, whose keys look like
/// `META:https://example.com` and `_https://example.com\0\x01key`. A guess: the files are packed, so
/// some are missed, and a wrong one is only a site with nothing stored.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn scan_origins(bytes: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for at in (0..bytes.len()).filter(|&i| bytes[i..].starts_with(b"http") && i > 0 && matches!(bytes[i - 1], b'_' | b':')) {
        let end = bytes[at..].iter().take(270).position(|b| !(b.is_ascii_alphanumeric() || b"-._:/".contains(b))).map_or(bytes.len().min(at + 270), |n| at + n);
        let origin = std::str::from_utf8(&bytes[at..end]).ok().and_then(origin_of);
        found.extend(origin.filter(|o| !found.contains(o)));
    }
    found
}

#[derive(Clone, Default, PartialEq)]
pub struct Shared {
    pub name: String,
    pub cookies: Vec<Cookie>,
    pub storage: Storage,
    /// How many pages of history came along (from Android; this wisp keeps no list of pages).
    pub pages: usize,
    /// The profile's small settings, by `TEXTS` name. `zoom` is in percent.
    pub texts: BTreeMap<String, String>,
    pub pinned: bool,
    pub lite: bool,
    pub seed: Option<[u8; 16]>,
    pub proxy: Proxy,
    /// The sender's profile never goes direct, so the copy must not either, even if its proxy did
    /// not come along.
    pub locked: bool,
}

/// Never what is in it.
impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Shared({}, {} cookies)", self.name, self.cookies.len())
    }
}

/// The small settings a shared profile carries. Those this wisp has no use for are kept as they
/// came only while the profile is being looked at.
const TEXTS: [&str; 8] = ["last_url", "zoom", "ua", "lang", "tz", "tz_auto", "rtc", "geo"];

fn list(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(","))
}

fn strings(items: &[&str]) -> String {
    list(items.iter().map(|s| js_string(s)))
}

impl Shared {
    pub fn to_json(&self) -> String {
        let mut out = vec![
            format!("\"wisp\":\"1\",\"name\":{},\"from\":\"{}\"", js_string(&self.name), std::env::consts::OS),
            format!(
                "\"flags\":{}",
                js_string(
                    &[(self.pinned, "pinned"), (self.lite, "lite"), (self.locked, "lock")]
                        .iter()
                        .filter_map(|(on, word)| on.then_some(*word))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            ),
        ];
        for (key, value) in self.texts.iter().filter(|(k, _)| TEXTS.contains(&k.as_str())) {
            out.push(format!("\"{key}\":{}", js_string(value)));
        }
        if let Some(seed) = self.seed {
            out.push(format!("\"seed\":\"{}\"", seed.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        }
        if self.proxy.is_on() {
            let p = &self.proxy;
            out.push(format!("\"proxy\":{}", strings(&[p.kind.word(), &p.host, &p.port.to_string(), &p.user, &p.pass])));
        }
        out.push("\"history\":[]".to_string());
        out.push(format!(
            "\"cookies\":{}",
            list(self.cookies.iter().map(|c| {
                let flags: String = [(c.secure, "s"), (c.http_only, "h"), (c.host_only, "o"), (c.same_site == "lax", "l"), (c.same_site == "strict", "t"), (c.same_site == "none", "n")]
                    .iter()
                    .filter_map(|(on, letter)| on.then_some(*letter))
                    .collect();
                strings(&[&c.name, &c.value, &c.domain, &c.path, &c.expires.to_string(), &flags])
            }))
        ));
        out.push(format!(
            "\"storage\":{}",
            list(self.storage.iter().map(|(origin, items)| format!("[{},{}]", js_string(origin), list(items.iter().map(|(k, v)| strings(&[k, v]))))))
        ));
        format!("{{{}}}", out.join(","))
    }

    pub fn from_json(text: &str) -> Option<Shared> {
        let root = json::parse(text)?;
        let text_of = |key: &str| root.get(key).and_then(Json::str);
        if text_of("wisp") != Some("1") {
            return None;
        }
        let rows = |key: &str| root.get(key).and_then(Json::arr).unwrap_or_default().iter().filter_map(|row| Some(row.arr()?.iter().map(|v| v.str().unwrap_or_default()).collect::<Vec<_>>()));
        let flags: Vec<&str> = text_of("flags").unwrap_or_default().split(' ').collect();
        let proxy = root
            .get("proxy")
            .and_then(Json::arr)
            .map(|f| f.iter().map(|v| v.str().unwrap_or_default()).collect::<Vec<_>>())
            .filter(|f| f.len() == 5)
            .and_then(|f| network::parse_proxy(&f.join("\t")).ok())
            .filter(Proxy::is_on);
        let seed = text_of("seed").filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).map(|s| {
            let mut seed = [0u8; 16];
            for (i, byte) in seed.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap_or(0);
            }
            seed
        });
        Some(Shared {
            name: text_of("name").filter(|n| crate::valid_name(n)).unwrap_or("shared").to_string(),
            cookies: rows("cookies")
                .filter_map(|f| {
                    let [name, value, domain, path, expires, flags] = f[..] else { return None };
                    let on = |letter: char| flags.contains(letter);
                    let same_site = if on('l') { "lax" } else if on('t') { "strict" } else if on('n') { "none" } else { "" };
                    let c = Cookie {
                        name: name.to_string(),
                        value: value.to_string(),
                        domain: domain.to_string(),
                        host_only: on('o'),
                        path: path.to_string(),
                        expires: expires.parse().unwrap_or(0).max(0),
                        secure: on('s'),
                        http_only: on('h'),
                        same_site,
                    };
                    c.valid().then_some(c)
                })
                .take(COOKIES_MAX)
                .collect(),
            storage: root
                .get("storage")
                .and_then(Json::arr)
                .unwrap_or_default()
                .iter()
                .filter_map(|site| {
                    let origin = site.arr()?.first()?.str().filter(|o| valid_origin(o))?;
                    Some((origin.to_string(), pairs(site.arr()?.get(1)?)))
                })
                .collect(),
            pages: rows("history").filter(|f| f.len() == 2 && f[0].starts_with("http")).take(200).count(),
            texts: TEXTS.iter().filter_map(|k| Some((k.to_string(), text_of(k).filter(|v| !v.is_empty() && v.len() <= 8192)?.to_string()))).collect(),
            pinned: flags.contains(&"pinned"),
            lite: flags.contains(&"lite"),
            seed,
            // One that has a proxy this wisp cannot read must not go out without it.
            locked: proxy.is_some() || flags.contains(&"lock") || !matches!(root.get("proxy"), None | Some(Json::Null)) && root.get("proxy").and_then(Json::arr).and_then(|f| f.first()?.str()) != Some("none"),
            proxy: proxy.unwrap_or_default(),
        })
    }

    /// The sites it signs you in to, for the receiver to read before saying yes: domains with a
    /// cookie or something saved, most cookies first.
    pub fn sites(&self) -> Vec<String> {
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for c in &self.cookies {
            *count.entry(c.domain.strip_prefix("www.").unwrap_or(&c.domain)).or_default() += 1;
        }
        for (origin, _) in self.storage.iter().filter(|(_, rows)| !rows.is_empty()) {
            let host = origin.split_once("://").map_or(origin.as_str(), |(_, rest)| rest);
            let host = host.split(':').next().unwrap_or(host);
            count.entry(host.strip_prefix("www.").unwrap_or(host)).or_default();
        }
        let mut sites: Vec<_> = count.into_iter().collect();
        sites.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        sites.into_iter().map(|(site, _)| site.to_string()).collect()
    }

    pub fn seal(&self, key: &[u8; 32]) -> Result<Vec<u8>, String> {
        let mut nonce = [0u8; 12];
        OsRng.fill_bytes(&mut nonce);
        let sealed = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key))
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: self.to_json().as_bytes(), aad: MAGIC })
            .map_err(|_| "The profile could not be encrypted.".to_string())?;
        Ok([MAGIC, &nonce, &sealed].concat())
    }

    /// The error is for the user to read.
    pub fn open(sealed: &[u8], key: &[u8; 32]) -> Result<Shared, String> {
        if sealed.len() < 32 || !sealed.starts_with(MAGIC) {
            return Err("That is not a shared wisp profile.".to_string());
        }
        let plain = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key))
            .decrypt(Nonce::from_slice(&sealed[4..16]), Payload { msg: &sealed[16..], aad: MAGIC })
            .map_err(|_| "The link is incomplete or was changed, so the profile cannot be opened. Ask for a new link.".to_string())?;
        let mut got = std::str::from_utf8(&plain).ok().and_then(Shared::from_json).ok_or_else(|| "This profile was made by a wisp this version cannot read. Update wisp.".to_string())?;
        got.storage.truncate(SITES_TAKEN); // each is visited when the profile is added
        Ok(got)
    }
}

/// `[[key, value], …]`, as a page's storage is written.
pub fn pairs(items: &Json) -> Vec<(String, String)> {
    let one = |item: &Json| match item.arr()? {
        [k, v] => Some((k.str()?.to_string(), v.str()?.to_string())),
        _ => None,
    };
    items.arr().unwrap_or_default().iter().filter_map(one).collect()
}

pub fn new_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    key
}

pub fn link(id: &str, key: &[u8; 32]) -> String {
    format!("{LINK}{id}.{}", b64(key))
}

const LINK_START: &str = "https://browser.yashnas.xyz/p";

/// The id and key of the first share link in `text`.
pub fn parse_link(text: &str) -> Option<(String, [u8; 32])> {
    let word = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_').len();
    text.match_indices(LINK_START).find_map(|(at, start)| {
        let rest = &text[at + start.len()..];
        let rest = rest.strip_prefix('/').unwrap_or(rest).strip_prefix('#')?;
        let (id, rest) = rest.split_at(word(rest));
        let rest = rest.strip_prefix('.')?;
        let key = &rest[..word(rest)];
        if id.len() != 22 || key.len() != 43 {
            return None;
        }
        Some((id.to_string(), unb64(key)?.try_into().ok()?))
    })
}

/// Every whole share link in `text`, each once.
pub fn parse_links(text: &str) -> Vec<(String, [u8; 32])> {
    let mut all: Vec<(String, [u8; 32])> = Vec::new();
    for (at, _) in text.match_indices(LINK_START) {
        // Up to the next one, so a broken link does not take the one after it for its own.
        let end = text[at + LINK_START.len()..].find(LINK_START).map_or(text.len(), |n| at + LINK_START.len() + n);
        if let Some(link) = parse_link(&text[at..end]).filter(|l| !all.contains(l)) {
            all.push(link);
        }
    }
    all
}

/// Cookies the user pasted: JSON from a cookie extension (Cookie-Editor, EditThisCookie, a
/// Playwright storage state), a Netscape cookies.txt, or a plain `a=1; b=2` line, which belongs to
/// `site`, an origin like `https://www.example.com`. Such a line does not say more, so its cookies
/// go to the whole site, with and without www, and to an http:// site as they are. Expired and
/// broken ones are left out.
pub fn parse_cookies(text: &str, site: Option<&str>, now: i64) -> Vec<Cookie> {
    if text.len() > PASTE_MAX {
        return Vec::new();
    }
    let text = text.trim().trim_start_matches('\u{feff}');
    let got: Vec<Cookie> = if text.starts_with(['[', '{']) {
        let root = json::parse(text);
        let items = root.as_ref().and_then(|r| r.arr().or_else(|| r.get("cookies")?.arr()));
        items.unwrap_or_default().iter().filter_map(from_extension).collect()
    } else if text.lines().any(|l| l.matches('\t').count() >= 6) {
        text.lines().filter_map(from_netscape).collect()
    } else if let Some((scheme, at)) = site.and_then(|s| s.split_once("://")) {
        let host = at.split(':').next().unwrap_or(at).to_ascii_lowercase();
        let ip = host.parse::<std::net::Ipv4Addr>().is_ok();
        let whole = host.strip_prefix("www.").filter(|h| h.contains('.')).unwrap_or(&host);
        let one = |pair: &str| {
            let (name, value) = pair.split_once('=').map(|(n, v)| (n.trim(), v.trim())).filter(|(n, _)| !n.is_empty())?;
            let alone = ip || name.starts_with("__Host-"); // the browser takes these for one host only
            Some(Cookie {
                name: name.to_string(),
                value: value.to_string(),
                domain: if alone { host.clone() } else { whole.to_string() },
                host_only: alone,
                path: "/".to_string(),
                secure: scheme != "http" || name.starts_with("__"),
                ..Cookie::default()
            })
        };
        text.strip_prefix("Cookie:").unwrap_or(text).split([';', '\n']).filter_map(one).collect()
    } else {
        Vec::new()
    };
    let mut seen = HashSet::new();
    got.into_iter()
        .filter(|c| c.valid() && (c.expires == 0 || c.expires > now))
        .filter(|c| seen.insert((c.name.clone(), c.domain.clone(), c.path.clone())))
        .take(COOKIES_MAX)
        .collect()
}

fn from_netscape(line: &str) -> Option<Cookie> {
    let http_only = line.starts_with("#HttpOnly_");
    if line.starts_with('#') && !http_only {
        return None;
    }
    let f: Vec<&str> = line.trim_start_matches("#HttpOnly_").split('\t').collect();
    let [domain, wide, path, secure, expires, name, value, ..] = f[..] else { return None };
    Some(Cookie {
        name: name.to_string(),
        value: value.to_string(),
        domain: domain.trim_start_matches('.').to_ascii_lowercase(),
        host_only: !wide.eq_ignore_ascii_case("TRUE"),
        path: path.to_string(),
        expires: expires.parse::<f64>().map_or(0, |t| t as i64).max(0),
        secure: secure.eq_ignore_ascii_case("TRUE"),
        http_only,
        same_site: "",
    })
}

fn from_extension(item: &Json) -> Option<Cookie> {
    let flag = |key: &str| item.get(key).and_then(Json::bool);
    let domain = item.get("domain")?.str()?.to_ascii_lowercase();
    let until = item.get("expirationDate").or_else(|| item.get("expires")).and_then(Json::num).filter(|&t| t > 0.0);
    Some(Cookie {
        name: item.get("name")?.str()?.to_string(),
        value: item.get("value").and_then(Json::str).unwrap_or_default().to_string(),
        host_only: flag("hostOnly").unwrap_or(!domain.starts_with('.')),
        domain: domain.trim_start_matches('.').to_string(),
        path: item.get("path").and_then(Json::str).unwrap_or("/").to_string(),
        expires: if flag("session") == Some(true) { 0 } else { until.map_or(0, |t| t as i64) },
        secure: flag("secure") == Some(true),
        http_only: flag("httpOnly") == Some(true),
        same_site: same_site(item.get("sameSite").and_then(Json::str).unwrap_or_default()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::Kind;

    fn cookie(name: &str, value: &str, domain: &str) -> Cookie {
        Cookie { name: name.into(), value: value.into(), domain: domain.into(), path: "/".into(), ..Cookie::default() }
    }

    /// A "proxy" this wisp cannot make sense of is still a proxy.
    #[test]
    fn whatever_is_said_of_a_proxy_that_is_not_none_locks() {
        let with = |proxy: &str| Shared::from_json(&format!(r#"{{"wisp":"1","name":"a"{proxy}}}"#)).unwrap().locked;
        for said in [r#""socks5://h:1""#, "{}", "[]", "[1,2]", "[null]", "7", "false", "true", r#"["socks9","h","1","",""]"#] {
            assert!(with(&format!(r#","proxy":{said}"#)), "{said}");
        }
        for unsaid in ["", r#","proxy":null"#, r#","proxy":["none"]"#] {
            assert!(!with(unsaid), "{unsaid}");
        }
    }

    fn sample() -> Shared {
        Shared {
            name: "work".into(),
            cookies: vec![
                Cookie { secure: true, http_only: true, same_site: "lax", expires: 1_900_000_000, ..cookie("sid", "a\"b\\c=é", "example.com") },
                Cookie { host_only: true, same_site: "strict", path: "/app".into(), ..cookie("x", "", "www.example.com") },
                cookie("t", "1", "other.org"),
            ],
            storage: vec![("https://example.com".into(), vec![("k".into(), "line\n<b>\u{1f600}".into())])],
            texts: [("last_url".to_string(), "https://example.com/in".to_string()), ("zoom".to_string(), "125".to_string())].into(),
            lite: true,
            seed: Some([0xab; 16]),
            proxy: Proxy { kind: Kind::Socks5, host: "p.example".into(), port: 1080, user: "u".into(), pass: "p w".into() },
            locked: true,
            ..Shared::default()
        }
    }

    #[test]
    fn a_sealed_profile_opens_with_its_link_only() {
        let (p, key) = (sample(), new_key());
        let sealed = p.seal(&key).unwrap();
        assert!(sealed.starts_with(b"WSP1") && !sealed.windows(7).any(|w| w == b"example"));
        assert_eq!(Shared::open(&sealed, &key).unwrap(), p);
        assert!(Shared::open(&sealed, &new_key()).is_err(), "another key");
        for at in [0, 5, 20, sealed.len() - 1] {
            let mut bad = sealed.clone();
            bad[at] ^= 1;
            assert!(Shared::open(&bad, &key).is_err(), "byte {at} changed");
        }
        assert!(Shared::open(b"WSP1", &key).is_err());
        let id = "abcdefghijklmnopqrstuv";
        let url = link(id, &key);
        assert_eq!(parse_link(&format!("look: {url} ok")), Some((id.to_string(), key)));
        assert_eq!(parse_link(&url.replace("/p/#", "/p#")), Some((id.to_string(), key)));
        for bad in [format!("{url}A"), url.replace("yashnas", "yashnaz"), url[..url.len() - 1].to_string(), url.replace("https", "http"), String::new()] {
            assert_eq!(parse_link(&bad), None, "{bad}");
        }
        assert_eq!(format!("{p:?}"), "Shared(work, 3 cookies)");
    }

    /// Sealed by Android's `SharedProfile.seal`, so both apps are held to one format.
    #[test]
    fn opens_what_android_sealed() {
        let Some((sealed, key)) = include_str!("share_android.txt").trim().split_once('\n') else { panic!("no sample") };
        let bytes: Vec<u8> = (0..sealed.len() / 2).map(|i| u8::from_str_radix(&sealed[2 * i..2 * i + 2], 16).unwrap()).collect();
        let (_, key) = parse_link(key).unwrap();
        let p = Shared::open(&bytes, &key).unwrap();
        assert_eq!((p.name.as_str(), p.cookies.len(), p.pages, p.lite, p.locked), ("work", 3, 1, true, true));
        assert_eq!(p.cookies, sample().cookies);
        assert_eq!(p.storage, sample().storage);
        assert_eq!((p.seed, &p.proxy, &p.texts), (sample().seed, &sample().proxy, &sample().texts));
    }

    /// Sealed by the iPhone app's `SharedProfile.seal` (`TEST_RUNNER_WISP_SEAL`).
    #[test]
    fn every_link_in_a_pasted_text_is_found_once() {
        let (a, b) = (link(&"a".repeat(22), &[1; 32]), link(&"b".repeat(22), &[2; 32]));
        let text = format!("giver: {a}\nsecond: {b}\nand again {a} https://browser.yashnas.xyz/p/#tooshort.x");
        let found = parse_links(&text);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].clone(), found[1].clone()), (parse_link(&a).unwrap(), parse_link(&b).unwrap()));
        assert!(parse_links("no link here").is_empty());
    }

    #[test]
    fn opens_what_iphone_sealed() {
        let Some((sealed, key)) = include_str!("share_iphone.txt").trim().split_once('\n') else { panic!("no sample") };
        let bytes: Vec<u8> = (0..sealed.len() / 2).map(|i| u8::from_str_radix(&sealed[2 * i..2 * i + 2], 16).unwrap()).collect();
        let (_, key) = parse_link(key).unwrap();
        let p = Shared::open(&bytes, &key).unwrap();
        assert_eq!((p.name.as_str(), p.cookies.len(), p.lite, p.locked), ("work", 3, true, true));
        assert_eq!(p.cookies, sample().cookies);
        assert_eq!(p.storage, sample().storage);
        assert_eq!((p.seed, &p.proxy), (sample().seed, &sample().proxy));
        assert_eq!(p.texts.get("last_url"), sample().texts.get("last_url"));
    }

    /// Writes a sample for Android's side of the same check: `WISP_SEAL=file cargo test seals_for`.
    #[test]
    fn seals_for_android() {
        let Some(file) = std::env::var_os("WISP_SEAL") else { return };
        let key = new_key();
        let hex: String = sample().seal(&key).unwrap().iter().map(|b| format!("{b:02x}")).collect();
        std::fs::write(file, format!("{hex}\n{}\n", link("abcdefghijklmnopqrstuv", &key))).unwrap();
    }

    #[test]
    fn a_strangers_profile_is_checked_part_by_part() {
        let p = Shared::from_json(
            r#"{"wisp":"1","name":"../x","flags":"lock pinned what","seed":"zz","proxy":["http","a b","1","",""],
            "cookies":[["a","1;domain=.com","e.com","/","0",""],["ok","1","e.com","/","-5","so"],["b","1","E com","/","0",""],["c","1","e.com","x","0",""],["short"],7],
            "storage":[["https://e.com/path",[["a","b"]]],["javascript://e",[]],["https://e.com",[["a","b"],["c"],["d",4]]]],"last_url":"","history":[["http://e","t"],["file:///x","t"]]}"#,
        )
        .unwrap();
        assert_eq!(p.name, "shared");
        assert_eq!(p.cookies, [Cookie { host_only: true, secure: true, ..cookie("ok", "1", "e.com") }]);
        assert_eq!(p.storage, [("https://e.com".to_string(), vec![("a".to_string(), "b".to_string())])]);
        assert_eq!((p.pages, p.pinned, p.seed, p.texts.len()), (1, true, None, 0));
        assert!(p.locked && !p.proxy.is_on(), "a broken proxy still means never direct");
        assert_eq!(Shared::from_json(r#"{"wisp":"2"}"#), None);
        assert_eq!(Shared::from_json("[]"), None);
    }

    /// A stranger's profile may name any number of sites; each would be visited when it is added.
    #[test]
    fn a_link_cannot_name_endless_sites() {
        let many = Shared { name: "a".into(), storage: (0..100_000).map(|n| (format!("https://s{n}.example"), Vec::new())).collect(), ..Shared::default() };
        let key = new_key();
        let got = Shared::open(&many.seal(&key).unwrap(), &key).unwrap();
        assert_eq!(got.storage.len(), SITES_TAKEN);
        assert_eq!(got.storage[..], many.storage[..SITES_TAKEN]);
    }

    #[test]
    fn a_huge_paste_is_not_read() {
        let one = "a=1;";
        assert!(parse_cookies(&one.repeat(PASTE_MAX / one.len() + 1), Some("https://e.com"), 0).is_empty());
        assert_eq!(parse_cookies(&one.repeat(1000), Some("https://e.com"), 0).len(), 1);
    }

    #[test]
    fn cookie_files_are_read() {
        let now = 1_700_000_000;
        let ext = r#"[{"domain":".example.com","expirationDate":1900000000.5,"hostOnly":false,"httpOnly":true,"name":"sid","path":"/","sameSite":"no_restriction","secure":true,"session":false,"storeId":"0","value":"v"},
            {"domain":"www.example.com","name":"s","value":"w","session":true,"expirationDate":5},{"domain":"e.com","name":"old","value":"1","expirationDate":1000},{"name":"nowhere","value":"1"}]"#;
        let got = parse_cookies(ext, None, now);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], Cookie { expires: 1_900_000_000, http_only: true, secure: true, same_site: "none", ..cookie("sid", "v", "example.com") });
        assert_eq!(got[1], Cookie { host_only: true, ..cookie("s", "w", "www.example.com") });
        let state = r#"{"cookies":[{"name":"a","value":"1","domain":"e.com","path":"/","expires":-1,"httpOnly":false,"secure":false,"sameSite":"Lax"}],"origins":[]}"#;
        assert_eq!(parse_cookies(state, None, now), [Cookie { host_only: true, same_site: "lax", ..cookie("a", "1", "e.com") }]);
        let txt = "# Netscape HTTP Cookie File\n.example.com\tTRUE\t/\tTRUE\t1900000000\tsid\tv\n#HttpOnly_e.com\tFALSE\t/x\tFALSE\t0\tb\t2\r\n";
        let got = parse_cookies(txt, None, now);
        assert_eq!(got[0], Cookie { expires: 1_900_000_000, secure: true, ..cookie("sid", "v", "example.com") });
        assert_eq!(got[1], Cookie { host_only: true, http_only: true, path: "/x".into(), ..cookie("b", "2", "e.com") });
        let line = parse_cookies("Cookie: a=1; b=x=y; a=2; =z", Some("https://Shop.example.com"), now);
        assert_eq!(line.iter().map(|c| (c.name.as_str(), c.value.as_str())).collect::<Vec<_>>(), [("a", "1"), ("b", "x=y")]);
        assert!(line.iter().all(|c| c.secure && !c.host_only && c.domain == "shop.example.com"));
        // Pasted for www, a login must reach the site with and without it; a __Host- cookie belongs to the one host; http stays http.
        let www = parse_cookies("a=1; __Host-b=2", Some("https://www.example.com"), now);
        assert_eq!(www[0], Cookie { secure: true, ..cookie("a", "1", "example.com") });
        assert_eq!(www[1], Cookie { secure: true, host_only: true, ..cookie("__Host-b", "2", "www.example.com") });
        assert_eq!(parse_cookies("a=1", Some("http://10.0.0.7:8080"), now), [Cookie { host_only: true, ..cookie("a", "1", "10.0.0.7") }]);
        assert_eq!(parse_cookies("a=1", Some("https://www.com"), now)[0].domain, "www.com");
        for nothing in ["", "a=1", "[", "{}", "hello"] {
            assert_eq!(parse_cookies(nothing, None, now), [], "{nothing:?}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn cookies_survive_the_webviews_own_type() {
        for c in sample().cookies {
            assert_eq!(c.to_view().domain(), Some(if c.host_only { c.domain.clone() } else { format!(".{}", c.domain) }.as_str()));
            assert_eq!(Cookie::from_view(&Cookie { host_only: true, ..c.clone() }.to_view()), Some(Cookie { host_only: false, ..c }));
        }
        let unsaid = wry::cookie::Cookie::build(("a", "1")).domain("e.com").same_site(wry::cookie::SameSite::None).build();
        assert_eq!(Cookie::from_view(&unsaid).unwrap().same_site, "");
    }

    #[test]
    fn origins_and_sites() {
        // A login kept in a site's storage alone is a login too.
        let shared = Shared { storage: vec![("https://www.stored.example".into(), vec![("k".into(), "v".into())])], ..Shared::default() };
        assert_eq!(shared.sites(), ["stored.example"]);
        assert_eq!(origin_of("HTTPS://user@Example.com:8443/a?b#c").as_deref(), Some("https://example.com:8443"));
        for bad in ["about:blank", "file:///etc", "https://", "https://a b/", "https://e.com:99999/"] {
            assert_eq!(origin_of(bad), None, "{bad}");
        }
        assert_eq!(sample().sites(), ["example.com", "other.org"]);
        let file = b"\x01\x02META:https://a.com\x01\x08_https://b.example:8443\0\x01key\"https://not.com/\"_https://a.com\0_http";
        assert_eq!(scan_origins(file), ["https://a.com", "https://b.example:8443"]);
    }
}
