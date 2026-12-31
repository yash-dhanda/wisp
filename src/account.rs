//! An account's keys, what is locked with them, and the questions a device asks the server
//! (docs/superpowers/specs/2026-12-30-accounts-design.md). What a device does with the answers is `sync.rs`.
//!
//! The password never leaves this computer: `Root` makes two keys from it, one to log in with and one
//! that opens the account's real key (`data`), which the server only has sealed. Nothing here prints a
//! key, and no error text has one in it.

use crate::{
    http,
    json::{self, Json},
    network::Proxy,
    userscripts::js_string,
};
use aes_gcm::{
    Aes256Gcm, Key as AesKey, Nonce,
    aead::{Aead, KeyInit, OsRng, Payload, rand_core::RngCore},
};

pub type Key = [u8; 32];
/// What the recovery code stands for.
pub type Recovery = [u8; 20];

const MAGIC: &[u8] = b"WSA1";
const ROUNDS: u32 = 600_000;
const DATA_KEY: &str = "wisp data key";
/// The record of what belongs to no profile: bookmarks, home page, search engine.
pub const COMMON: &str = "00000000000000000000000000000001";
/// The largest sealed record the server takes.
pub const RECORD_MAX: usize = 6 * 1024 * 1024;
/// The most a record may hold once unpacked. Sent packed (and then held to `RECORD_MAX`), so without
/// this a few kilobytes could be made to fill a device's memory.
pub const UNPACKED_MAX: usize = 32 * 1024 * 1024;

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

/// SHA-256 in hex.
pub fn hash(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The username as the server knows it, or what is wrong with it.
pub fn username(typed: &str) -> Result<String, String> {
    let user = typed.trim().to_lowercase();
    if !(3..=32).contains(&user.len()) {
        return Err("A username has 3 to 32 characters.".to_string());
    }
    let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !fits(user.as_bytes()[0]) || !user.bytes().all(|b| fits(b) || b"._-".contains(&b)) {
        return Err("A username has letters a to z, digits, dots, - and _ only, and starts with a letter or a digit.".to_string());
    }
    Ok(user)
}

/// What the password gives. 600,000 rounds take a while: never on the window's thread.
#[cfg_attr(test, derive(Clone))]
pub struct Root(Key);

impl Root {
    pub fn new(user: &str, password: &str) -> Root {
        let password = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(password);
        let mut root = [0; 32];
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), format!("wisp account 1:{user}").as_bytes(), ROUNDS, &mut root);
        Root(root)
    }
    /// Sent to the server to log in.
    pub fn auth(&self) -> Key {
        hkdf(&self.0, "wisp auth")
    }
    /// Never sent: opens the sealed `data`.
    pub fn wrap(&self) -> Key {
        hkdf(&self.0, "wisp wrap")
    }
}

fn hkdf(key: &[u8], info: &str) -> Key {
    let mut out = [0; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(None, key).expand(info.as_bytes(), &mut out).expect("32 bytes are few enough");
    out
}

pub fn recovery_auth(code: &Recovery) -> Key {
    hkdf(code, "wisp recovery auth")
}

pub fn recovery_wrap(code: &Recovery) -> Key {
    hkdf(code, "wisp recovery wrap")
}

pub fn seal(key: &Key, plain: &[u8], extra: &str) -> Vec<u8> {
    seal_with(key, plain, extra, random())
}

fn seal_with(key: &Key, plain: &[u8], extra: &str, nonce: [u8; 12]) -> Vec<u8> {
    let extra = [MAGIC, extra.as_bytes()].concat();
    let sealed = Aes256Gcm::new(AesKey::<Aes256Gcm>::from_slice(key))
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad: &extra })
        .expect("AES-GCM takes anything under 64 GB");
    [MAGIC, &nonce, &sealed].concat()
}

pub fn open(key: &Key, sealed: &[u8], extra: &str) -> Option<Vec<u8>> {
    if sealed.len() < 32 || !sealed.starts_with(MAGIC) {
        return None;
    }
    let extra = [MAGIC, extra.as_bytes()].concat();
    Aes256Gcm::new(AesKey::<Aes256Gcm>::from_slice(key)).decrypt(Nonce::from_slice(&sealed[4..16]), Payload { msg: &sealed[16..], aad: &extra }).ok()
}

pub fn wrap_data(wrap: &Key, data: &Key) -> Vec<u8> {
    seal(wrap, data, DATA_KEY)
}

pub fn unwrap_data(wrap: &Key, sealed: &[u8]) -> Option<Key> {
    open(wrap, sealed, DATA_KEY)?.try_into().ok()
}

/// A record as the server holds it: packed (raw DEFLATE), then locked. The version is part of the lock,
/// so an old one cannot pass as new.
pub fn seal_record(data: &Key, id: &str, version: u64, text: &str) -> Vec<u8> {
    let packed = miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6);
    seal(&record_key(data, id), &packed, &format!("record {id} {version}"))
}

pub fn open_record(data: &Key, id: &str, version: u64, sealed: &[u8]) -> Option<String> {
    let packed = open(&record_key(data, id), sealed, &format!("record {id} {version}"))?;
    String::from_utf8(miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, UNPACKED_MAX).ok()?).ok()
}

fn record_key(data: &Key, id: &str) -> Key {
    hkdf(data, &format!("wisp record {id}"))
}

/// Crockford's base32: no I, L, O or U.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The recovery code as it is shown: 8 groups of 4.
pub fn recovery_text(code: &Recovery) -> String {
    let (mut text, mut bits, mut n) = (String::new(), 0, 0u32);
    for &byte in code {
        n = n << 8 | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            if text.len() % 5 == 4 {
                text.push('-');
            }
            text.push(LETTERS[(n >> bits & 31) as usize] as char);
        }
    }
    text
}

/// The code as someone typed it.
pub fn recovery_read(typed: &str) -> Option<Recovery> {
    let (mut out, mut bits, mut n, mut count) = (Vec::with_capacity(20), 0, 0u32, 0);
    for c in typed.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        let letter = match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        n = n << 5 | LETTERS.iter().position(|&l| l as char == letter)? as u32;
        (bits, count) = (bits + 5, count + 1);
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
        }
    }
    if count == 32 { out.try_into().ok() } else { None }
}

const URL64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url without padding, as every binary value in JSON and in a share link is written.
pub fn b64(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            text.push(URL64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    text
}

pub fn unb64(text: &str) -> Option<Vec<u8>> {
    if text.len() % 4 == 1 {
        return None;
    }
    let (mut out, mut bits, mut n) = (Vec::with_capacity(text.len() * 3 / 4), 0, 0u32);
    for b in text.bytes() {
        n = n << 6 | URL64.iter().position(|&c| c == b)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ---- the server -----------------------------------------------------------------------------------

pub const API: &str = "https://browser.yashnas.xyz/api/account";

/// How a request leaves. The app has `Net`; the tests also have servers that misbehave.
pub trait Wire: Send + Sync {
    /// The status and the body, or in words why there is no whole answer.
    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], most: usize) -> Result<(u16, Vec<u8>), String>;
}

/// Straight from this computer: an account belongs to the device and to no profile, so no profile's
/// proxy is involved.
pub struct Net(pub String);

impl Wire for Net {
    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], most: usize) -> Result<(u16, Vec<u8>), String> {
        let r = http::send(&Proxy::default(), &http::Request { method, url: &format!("{}{path}", self.0), headers, body, most })?;
        Ok((r.status, r.body))
    }
}

/// Why something did not work. `text` is for the user, and names nothing of theirs.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// The server does not know this session any more. Nothing is removed for that.
    LoggedOut,
    /// Only the active device may do that, and this one is not it (any more): ask for the state.
    NotActive,
    /// Not one more than the version the server has: this one.
    Version(u64),
    NotFound,
    /// The record is over the limit.
    TooBig(String),
    /// The account holds as many profiles as it may.
    Full(String),
    /// Wrong password or recovery code.
    Wrong(String),
    Taken,
    /// No answer, or none that makes sense. Try again later.
    Other(String),
}

impl Fault {
    pub fn text(&self) -> String {
        match self {
            Fault::LoggedOut => "The server does not know this device any more. Log in again.".to_string(),
            Fault::NotActive => "You logged in on another device.".to_string(),
            Fault::Version(_) => "Another version was saved first.".to_string(),
            Fault::NotFound => "The server does not have that.".to_string(),
            Fault::Taken => "That username is taken. Pick another one, or log in if it is yours.".to_string(),
            Fault::TooBig(why) | Fault::Full(why) | Fault::Wrong(why) | Fault::Other(why) => why.clone(),
        }
    }
}

/// The JSON object of an answer with status `want`, or why there is none. An answer counts only when
/// all of it can be read: a page put in between by some network is not wisp's server.
fn ask(wire: &dyn Wire, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], want: u16) -> Result<Json, Fault> {
    ask_for(wire, method, path, headers, body, want, ANSWER_MAX)
}

/// As `ask`, for an answer of up to `most` bytes.
fn ask_for(wire: &dyn Wire, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], want: u16, most: usize) -> Result<Json, Fault> {
    let (status, body) = wire.send(method, path, headers, body, most).map_err(Fault::Other)?;
    if status != want {
        return Err(refused(status, &body));
    }
    object(&body).ok_or_else(nonsense)
}

fn object(body: &[u8]) -> Option<Json> {
    json::parse(std::str::from_utf8(body).ok()?).filter(|j| matches!(j, Json::Obj(_)))
}

fn refused(status: u16, body: &[u8]) -> Fault {
    let said = object(body);
    let word = |key: &str| said.as_ref().and_then(|j| j.get(key)?.str());
    let Some(why) = word("error").map(|why| why.chars().take(200).collect::<String>()) else {
        return Fault::Other(format!("The server answered {status}."));
    };
    match (status, word("code")) {
        (401, _) => Fault::LoggedOut,
        (403, Some("wrong")) => Fault::Wrong(why),
        (403, _) if word("state").is_some() => Fault::NotActive,
        (404, _) => Fault::NotFound,
        (409, Some("taken")) => Fault::Taken,
        (409, _) => said.as_ref().and_then(|j| whole(j.get("version")?)).map_or(Fault::Other(why), Fault::Version),
        (413, Some("full")) => Fault::Full(why),
        (413, _) => Fault::TooBig(why),
        _ => Fault::Other(why),
    }
}

/// A whole number that JSON can hold exactly.
fn whole(n: &Json) -> Option<u64> {
    n.num().filter(|n| n.fract() == 0.0 && (0.0..9e15).contains(n)).map(|n| n as u64)
}

fn standing(answer: &Json) -> Option<Standing> {
    let state = match answer.get("state")?.str()? {
        "active" => State::Active,
        "replaced" => State::Replaced,
        _ => return None,
    };
    let other = answer.get("other").and_then(|o| Some(Other { device: o.get("device")?.str()?.chars().filter(|c| !c.is_control()).take(60).collect(), at: whole(o.get("at")?)? }));
    Some((state, other))
}

fn logged_in(answer: &Json) -> Option<Login> {
    let session = answer.get("session")?.str().filter(|s| valid_token(s))?.to_string();
    Some(Login { session, wrapped: unb64(answer.get("wrapped")?.str()?)? })
}

/// It goes into a header, so nothing but what the server makes.
pub fn valid_token(token: &str) -> bool {
    token.len() == 43 && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A JSON object of strings.
fn fields(all: &[(&str, &str)]) -> Vec<u8> {
    let all: Vec<String> = all.iter().map(|(k, v)| format!("\"{k}\":{}", js_string(v))).collect();
    format!("{{{}}}", all.join(",")).into_bytes()
}

fn nonsense() -> Fault {
    Fault::Other(NONSENSE.to_string())
}

/// The largest answer that is neither a record nor the list of them.
const ANSWER_MAX: usize = 1024 * 1024;
/// The list of records. It names deleted ones too, for good, at about 100 bytes each.
const LIST_MAX: usize = 16 * 1024 * 1024;
const NONSENSE: &str = "The server's answer made no sense.";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Active,
    Replaced,
}

/// Another device of the account: its name, and when it logged in (ms since 1970).
#[derive(Clone, Debug, PartialEq)]
pub struct Other {
    pub device: String,
    pub at: u64,
}

pub type Standing = (State, Option<Other>);

pub struct Login {
    pub session: String,
    pub wrapped: Vec<u8>,
}

/// A record in the server's list.
#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub id: String,
    pub version: u64,
    pub gone: bool,
}

/// What makes an account. The recovery code and `data` are made here and nowhere else.
pub struct New<'a> {
    pub user: &'a str,
    pub root: &'a Root,
    pub data: &'a Key,
    pub recovery: &'a Recovery,
    pub device: &'a str,
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn create(wire: &dyn Wire, new: &New) -> Result<String, Fault> {
    let body = fields(&[
        ("user", new.user),
        ("auth", &b64(&new.root.auth())),
        ("recovery_auth", &b64(&recovery_auth(new.recovery))),
        ("wrapped", &b64(&wrap_data(&new.root.wrap(), new.data))),
        ("wrapped_recovery", &b64(&wrap_data(&recovery_wrap(new.recovery), new.data))),
        ("device", new.device),
    ]);
    let answer = ask(wire, "POST", "/new", &[], &body, 201)?;
    answer.get("session").and_then(Json::str).filter(|s| valid_token(s)).map(str::to_string).ok_or_else(nonsense)
}

pub fn login(wire: &dyn Wire, user: &str, root: &Root, device: &str) -> Result<Login, Fault> {
    let body = fields(&[("user", user), ("auth", &b64(&root.auth())), ("device", device)]);
    logged_in(&ask(wire, "POST", "/login", &[], &body, 200)?).ok_or_else(nonsense)
}

/// The recovery code opens the data key; then a new password takes the old one's place.
pub fn recover(wire: &dyn Wire, user: &str, code: &Recovery, root: &Root, device: &str) -> Result<(Login, Key), Fault> {
    let auth = b64(&recovery_auth(code));
    let answer = ask(wire, "POST", "/recover/open", &[], &fields(&[("user", user), ("recovery_auth", &auth)]), 200)?;
    let sealed = answer.get("wrapped_recovery").and_then(|w| unb64(w.str()?)).ok_or_else(nonsense)?;
    let data = unwrap_data(&recovery_wrap(code), &sealed).ok_or_else(nonsense)?;
    let wrapped = b64(&wrap_data(&root.wrap(), &data));
    let body = fields(&[("user", user), ("recovery_auth", &auth), ("auth", &b64(&root.auth())), ("wrapped", &wrapped), ("device", device)]);
    let login = logged_in(&ask(wire, "POST", "/recover", &[], &body, 200)?).ok_or_else(nonsense)?;
    Ok((login, data))
}

/// Someone logged in.
pub struct Session<'a> {
    pub wire: &'a dyn Wire,
    pub user: &'a str,
    pub token: &'a str,
}

impl Session<'_> {
    fn ask(&self, method: &str, path: &str, version: Option<u64>, body: &[u8]) -> Result<Json, Fault> {
        self.ask_for(method, path, version, body, ANSWER_MAX)
    }

    fn ask_for(&self, method: &str, path: &str, version: Option<u64>, body: &[u8], most: usize) -> Result<Json, Fault> {
        let bearer = format!("Bearer {}", self.token);
        let version = version.map(|v| v.to_string());
        let mut headers = vec![("X-Wisp-User", self.user), ("Authorization", bearer.as_str())];
        headers.extend(version.as_deref().map(|v| ("X-Wisp-Version", v)));
        ask_for(self.wire, method, path, &headers, body, 200, most)
    }

    pub fn state(&self) -> Result<Standing, Fault> {
        standing(&self.ask("GET", "/state", None, b"")?).ok_or_else(nonsense)
    }

    /// This device logged out.
    pub fn release(&self) -> Result<(), Fault> {
        self.ask("POST", "/release", None, b"").map(drop)
    }

    pub fn password(&self, old: &Root, new: &Root, data: &Key) -> Result<(), Fault> {
        let body = fields(&[("old_auth", &b64(&old.auth())), ("auth", &b64(&new.auth())), ("wrapped", &b64(&wrap_data(&new.wrap(), data)))]);
        self.ask("POST", "/password", None, &body).map(drop)
    }

    pub fn records(&self) -> Result<Vec<Remote>, Fault> {
        let answer = self.ask_for("GET", "/records", None, b"", LIST_MAX)?;
        let one = |r: &Json| {
            let id = r.get("id")?.str().filter(|id| valid_id(id))?.to_string();
            Some(Remote { id, version: whole(r.get("version")?).filter(|v| *v > 0)?, gone: r.get("gone")?.bool()? })
        };
        // One that cannot be read spoils the list: what is missing from it must not be guessed at.
        answer.get("records").and_then(|all| all.arr()?.iter().map(one).collect()).ok_or_else(nonsense)
    }

    pub fn get(&self, id: &str) -> Result<Vec<u8>, Fault> {
        let bearer = format!("Bearer {}", self.token);
        let headers = [("X-Wisp-User", self.user), ("Authorization", bearer.as_str())];
        let (status, body) = self.wire.send("GET", &format!("/records/{id}"), &headers, b"", RECORD_MAX).map_err(Fault::Other)?;
        if status == 200 { Ok(body) } else { Err(refused(status, &body)) }
    }

    pub fn put(&self, id: &str, version: u64, sealed: &[u8]) -> Result<(), Fault> {
        let answer = self.ask("PUT", &format!("/records/{id}"), Some(version), sealed)?;
        if answer.get("version").and_then(whole) == Some(version) { Ok(()) } else { Err(nonsense()) }
    }

    pub fn delete(&self, id: &str, version: u64) -> Result<(), Fault> {
        self.ask("DELETE", &format!("/records/{id}"), Some(version), b"").map(drop)
    }

    /// The whole account, at once and for good.
    pub fn erase(&self, root: &Root) -> Result<(), Fault> {
        self.ask("DELETE", "", None, &fields(&[("auth", &b64(&root.auth()))])).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> Json {
        json::parse(include_str!("../site/worker/account-vectors.json")).unwrap()
    }

    fn hex(v: &Json, key: &str) -> Vec<u8> {
        let text = v.get(key).and_then(Json::str).unwrap_or_else(|| panic!("no {key}"));
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    fn word(v: &Json, key: &str) -> String {
        v.get(key).and_then(Json::str).unwrap().to_string()
    }

    /// The list names deleted records too, for good, so it grows past what 2,000 live ones take.
    #[test]
    fn a_list_of_many_records_is_still_read() {
        struct Long(String);
        impl Wire for Long {
            fn send(&self, _: &str, _: &str, _: &[(&str, &str)], _: &[u8], most: usize) -> Result<(u16, Vec<u8>), String> {
                if self.0.len() > most { Err("The server's answer is too big.".to_string()) } else { Ok((200, self.0.clone().into_bytes())) }
            }
        }
        let one = |n: u32| format!(r#"{{"id":"{n:032x}","version":2,"size":6291456,"at":1798000000000,"gone":true}}"#);
        let wire = Long(format!(r#"{{"records":[{}]}}"#, (0..20_000).map(one).collect::<Vec<_>>().join(",")));
        let session = Session { wire: &wire, user: "someone", token: "t" };
        assert_eq!(session.records().map(|all| all.len()), Ok(20_000));
    }

    #[test]
    fn the_password_gives_the_keys_every_platform_gets() {
        let v = vectors();
        for password in ["password", "password_decomposed"] {
            let root = Root::new(&word(&v, "user"), &word(&v, password));
            assert_eq!(root.0.to_vec(), hex(&v, "root"), "{password}");
            assert_eq!(root.auth().to_vec(), hex(&v, "auth"));
            assert_eq!(root.wrap().to_vec(), hex(&v, "wrap"));
            assert_eq!(unwrap_data(&root.wrap(), &hex(&v, "wrapped")).unwrap().to_vec(), hex(&v, "data"));
        }
    }

    #[test]
    fn the_recovery_code_reads_back_however_it_is_typed() {
        let v = vectors();
        let code: Recovery = hex(&v, "recovery").try_into().unwrap();
        assert_eq!(recovery_text(&code), word(&v, "recovery_text"));
        assert_eq!(recovery_read(&word(&v, "recovery_text")), Some(code));
        assert_eq!(recovery_read(&word(&v, "recovery_typed")), Some(code));
        assert_eq!(recovery_auth(&code).to_vec(), hex(&v, "recovery_auth"));
        assert_eq!(recovery_wrap(&code).to_vec(), hex(&v, "recovery_wrap"));
        assert_eq!(unwrap_data(&recovery_wrap(&code), &hex(&v, "wrapped_recovery")).unwrap().to_vec(), hex(&v, "data"));
        for bad in ["", "ABCD", &word(&v, "recovery_text")[1..], &word(&v, "recovery_text").replacen(|c: char| c != '-', "U", 1), &format!("{}0", word(&v, "recovery_text")), "é"] {
            assert_eq!(recovery_read(bad), None, "{bad}");
        }
        let one: Recovery = random();
        assert_eq!(recovery_read(&recovery_text(&one).to_lowercase().replace('-', " ")), Some(one));
    }

    #[test]
    fn a_record_is_packed_before_it_is_locked() {
        let (data, text) = (random(), r#"["https://example.com/a","A page"],"#.repeat(20_000));
        let sealed = seal_record(&data, COMMON, 1, &text);
        assert!(sealed.len() < text.len() / 20, "{} bytes of {}", sealed.len(), text.len());
        assert_eq!(open_record(&data, COMMON, 1, &sealed), Some(text));
    }

    #[test]
    fn a_record_that_unpacks_past_the_limit_is_not_opened() {
        let data = random();
        let lock = |plain: &[u8]| seal(&record_key(&data, COMMON), &miniz_oxide::deflate::compress_to_vec(plain, 6), &format!("record {COMMON} 1"));
        assert_eq!(open_record(&data, COMMON, 1, &lock(&vec![b'a'; UNPACKED_MAX])).map(|t| t.len()), Some(UNPACKED_MAX));
        assert_eq!(open_record(&data, COMMON, 1, &lock(&vec![b'a'; UNPACKED_MAX + 1])), None);
    }

    #[test]
    fn a_record_opens_only_as_the_version_it_is() {
        let v = vectors();
        let r = v.get("record").unwrap();
        let (data, id, sealed): (Key, _, _) = (hex(&v, "data").try_into().unwrap(), word(r, "id"), hex(r, "sealed"));
        assert_eq!(open_record(&data, &id, 7, &sealed), Some(word(r, "text")));
        assert_eq!(open_record(&data, &id, 8, &sealed), None, "an old version is not a new one");
        assert_eq!(open_record(&data, COMMON, 7, &sealed), None, "nor another record");
        assert_eq!(open_record(&random(), &id, 7, &sealed), None);
        for cut in [0, 3, 16, 31, sealed.len() - 1] {
            assert_eq!(open_record(&data, &id, 7, &sealed[..cut]), None);
        }
        // Packed by each app's own compressor.
        let made = v.get("made").and_then(Json::arr).unwrap_or_default();
        assert_eq!(made.len(), 2);
        for m in made {
            let version = if word(m, "by") == "iphone" { 9 } else { 8 };
            assert_eq!(open_record(&data, &id, version, &hex(m, "sealed")), Some(word(m, "text")), "{}", word(m, "by"));
        }
        let again = seal_record(&data, &id, 1, "hé");
        assert_eq!(open_record(&data, &id, 1, &again), Some("hé".to_string()));
        assert_ne!(again, seal_record(&data, &id, 1, "hé"), "a nonce is used once");
    }

    #[test]
    fn sealing_gives_the_bytes_every_platform_gives() {
        let v = vectors();
        let wrapped = hex(&v, "wrapped");
        let nonce: [u8; 12] = wrapped[4..16].try_into().unwrap();
        assert_eq!(seal_with(&hex(&v, "wrap").try_into().unwrap(), &hex(&v, "data"), DATA_KEY, nonce), wrapped);
    }

    #[test]
    fn usernames_are_tidied_and_checked() {
        assert_eq!(username("  Demo.User-1 ").unwrap(), "demo.user-1");
        assert_eq!(username("0ab").unwrap(), "0ab");
        for bad in ["", "ab", "-abc", ".abc", "a b c", "é23", &"x".repeat(33), "a/b/c", "abc\n1"] {
            assert!(username(bad).is_err(), "{bad:?}");
        }
        assert!(username(&"x".repeat(32)).is_ok());
    }

    #[test]
    fn binary_values_travel_as_base64url_without_padding() {
        assert_eq!(b64(&[0xfb, 0xff, 0xfe, 0x01]), "-__-AQ");
        assert_eq!(b64(b""), "");
        for len in 0..70 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37) as u8).collect();
            assert_eq!(unb64(&b64(&bytes)), Some(bytes));
        }
        for bad in ["A", "AA=", "AA+A", "é"] {
            assert_eq!(unb64(bad), None, "{bad}");
        }
    }

    /// Always the same answer, or none.
    struct Says(Result<(u16, Vec<u8>), String>);
    impl Wire for Says {
        fn send(&self, _: &str, _: &str, _: &[(&str, &str)], _: &[u8], _: usize) -> Result<(u16, Vec<u8>), String> {
            self.0.clone()
        }
    }
    fn says(status: u16, body: &str) -> Says {
        Says(Ok((status, body.as_bytes().to_vec())))
    }
    fn state(wire: &Says) -> Result<Standing, Fault> {
        Session { wire, user: "u", token: "t" }.state()
    }

    #[test]
    fn only_a_whole_answer_with_status_200_says_replaced() {
        let good = r#"{"state":"replaced","other":{"device":"iPhone","at":1700000000000}}"#;
        assert_eq!(state(&says(200, good)), Ok((State::Replaced, Some(Other { device: "iPhone".into(), at: 1_700_000_000_000 }))));
        for (status, body) in [(201, good), (202, good), (204, good), (206, good), (302, good), (401, good), (403, good), (404, good), (500, good), (503, good)] {
            assert!(state(&says(status, body)).is_err(), "{status}");
        }
        for body in [
            &good[..good.len() - 1],
            &good[..20],
            "",
            "replaced",
            "\"replaced\"",
            "[\"replaced\"]",
            "<!doctype html><title>replaced</title>",
            r#"{"state":"Replaced","other":null}"#,
            r#"{"state":"replaced ","other":null}"#,
            r#"{"state":["replaced"]}"#,
            r#"{"error":"replaced"}"#,
            r#"{"other":{"state":"replaced"}}"#,
        ] {
            assert!(matches!(state(&says(200, body)), Err(Fault::Other(_))), "{body}");
        }
        assert!(matches!(state(&Says(Err("The server did not answer in time.".into()))), Err(Fault::Other(_))));
    }

    #[test]
    fn each_refusal_is_told_apart() {
        let put = |status, body: &str| Session { wire: &says(status, body), user: "u", token: "t" }.put(COMMON, 2, b"x").unwrap_err();
        assert_eq!(put(401, r#"{"error":"Log in again."}"#), Fault::LoggedOut);
        assert_eq!(put(403, r#"{"error":"You logged in on another device.","state":"replaced"}"#), Fault::NotActive);
        assert_eq!(put(409, r#"{"error":"Another version was saved first.","version":5}"#), Fault::Version(5));
        assert_eq!(put(413, r#"{"error":"Too big.","code":"big"}"#), Fault::TooBig("Too big.".into()));
        assert_eq!(put(413, r#"{"error":"Full.","code":"full"}"#), Fault::Full("Full.".into()));
        assert_eq!(put(404, r#"{"error":"Not found"}"#), Fault::NotFound);
        for (status, body) in [(500, "<html>"), (502, ""), (409, "{}"), (409, "<html>"), (200, "<html>"), (200, "{\"version\":2"), (200, r#"{"version":3}"#), (404, "<html>")] {
            assert!(matches!(put(status, body), Fault::Other(_)), "{status} {body}");
        }
        assert!(matches!(login(&says(403, r#"{"error":"Wrong username or password.","code":"wrong"}"#), "u", &Root([1; 32]), "d").err(), Some(Fault::Wrong(_))));
        assert!(matches!(login(&says(429, r#"{"error":"Too many wrong tries. Wait 15 minutes."}"#), "u", &Root([1; 32]), "d").err(), Some(Fault::Other(w)) if w.contains("15 minutes")));
    }

    #[test]
    fn a_200_that_is_not_the_promised_answer_is_none_for_any_request() {
        let (root, key) = (Root([1; 32]), [2; 32]);
        let new = New { user: "u", root: &root, data: &key, recovery: &[3; 20], device: "d" };
        // A page of the Wi-Fi, an answer cut off, and things that are JSON but no object.
        for body in ["<html><body>Sign in to the Wi-Fi</body></html>", "", "{", r#"{"version":2"#, "[]", "null", "true", "\"ok\"", "200"] {
            let wire = says(200, body);
            let s = Session { wire: &wire, user: "u", token: "t" };
            let all = [
                ("state", s.state().err()), ("release", s.release().err()), ("password", s.password(&root, &root, &key).err()),
                ("records", s.records().err()), ("put", s.put(COMMON, 2, b"x").err()), ("delete", s.delete(COMMON, 2).err()), ("erase", s.erase(&root).err()),
                ("login", login(&wire, "u", &root, "d").err()), ("recover", recover(&wire, "u", &[3; 20], &root, "d").err()), ("new", create(&says(201, body), &new).err()),
            ];
            for (what, said) in all {
                assert!(matches!(said, Some(Fault::Other(_))), "{what}: {body}");
            }
        }
        // An object without what was promised, or with another status than that.
        for (status, body) in [(200, "{}"), (200, r#"{"version":1}"#), (200, r#"{"version":"2"}"#), (200, r#"{"version":null}"#), (201, r#"{"version":2}"#), (204, r#"{"version":2}"#)] {
            assert!(Session { wire: &says(status, body), user: "u", token: "t" }.put(COMMON, 2, b"x").is_err(), "{status} {body}");
        }
        for status in [201, 202, 204, 302] {
            let wire = says(status, "{}");
            let s = Session { wire: &wire, user: "u", token: "t" };
            assert!(s.release().is_err() && s.delete(COMMON, 2).is_err() && s.erase(&root).is_err(), "{status}");
        }
    }

    #[test]
    fn a_list_with_anything_odd_in_it_is_no_list() {
        let list = |body: &str| Session { wire: &says(200, body), user: "u", token: "t" }.records();
        let one = format!(r#"{{"id":"{COMMON}","version":3,"size":10,"at":1,"gone":false}}"#);
        assert_eq!(list(&format!(r#"{{"records":[{one}]}}"#)).unwrap(), [Remote { id: COMMON.into(), version: 3, gone: false }]);
        assert_eq!(list(r#"{"records":[]}"#).unwrap(), []);
        for bad in [
            "{}".to_string(),
            r#"{"records":null}"#.to_string(),
            format!(r#"{{"records":[{one},{{}}]}}"#),
            format!(r#"{{"records":[{}]}}"#, one.replace("false", "\"yes\"")),
            format!(r#"{{"records":[{}]}}"#, one.replace(":3,", ":-3,")),
            format!(r#"{{"records":[{}]}}"#, one.replace(":3,", ":3.5,")),
            format!(r#"{{"records":[{}]}}"#, one.replace(COMMON, "../state")),
            format!(r#"{{"records":[{one}"#),
        ] {
            assert!(matches!(list(&bad), Err(Fault::Other(_))), "{bad}");
        }
    }

    #[test]
    fn no_text_for_the_user_quotes_a_key() {
        let root = Root([7; 32]);
        for wire in [says(500, &b64(&root.auth())), says(200, &format!("{{{}", b64(&root.auth()))), Says(Err("The connection to the server was lost.".into()))] {
            let why = login(&wire, "someone", &root, "Mac").err().unwrap();
            let text = format!("{why:?} {}", why.text());
            assert!(!text.contains(&b64(&root.auth())) && !text.contains("someone"), "{text}");
            assert!(!why.text().is_empty());
        }
    }

    /// Against `site/worker/dev.sh 8801 <folder>`; without it running this only says so.
    #[test]
    fn a_real_server_agrees() {
        let Some(wire) = local_server() else { return };
        let user = format!("t{}", hex_of(&random::<6>()));
        let (root, data, recovery) = (Root::new(&user, "correct horse"), random(), random());
        let new = New { user: &user, root: &root, data: &data, recovery: &recovery, device: "Mac \"é\"" };
        let token = create(&wire, &new).unwrap();
        assert_eq!(create(&wire, &new), Err(Fault::Taken));
        let one = Session { wire: &wire, user: &user, token: &token };
        assert_eq!(one.state(), Ok((State::Active, None)));
        let id = hex_of(&random::<16>());
        let sealed = seal_record(&data, &id, 1, "{}");
        one.put(&id, 1, &sealed).unwrap();
        assert_eq!(one.put(&id, 1, &sealed), Err(Fault::Version(1)));
        assert_eq!(one.get(&id).unwrap(), sealed);
        assert_eq!(one.records().unwrap(), [Remote { id: id.clone(), version: 1, gone: false }]);

        assert!(matches!(login(&wire, &user, &Root([0; 32]), "x"), Err(Fault::Wrong(_))));
        let second = login(&wire, &user, &root, "PC").unwrap();
        assert_eq!(unwrap_data(&root.wrap(), &second.wrapped), Some(data));
        let two = Session { wire: &wire, user: &user, token: &second.session };
        assert_eq!(two.state().unwrap(), (State::Active, None), "nothing is waited for");
        assert_eq!(one.records(), Err(Fault::NotActive));
        let (state, other) = one.state().unwrap();
        assert_eq!((state, other.unwrap().device.as_str()), (State::Replaced, "PC"));
        one.release().unwrap();
        assert_eq!(one.state().unwrap().0, State::Replaced, "one that was taken over is not forgotten");
        assert_eq!(two.state().unwrap(), (State::Active, None));
        two.delete(&id, 2).unwrap();
        assert_eq!(two.records().unwrap(), [Remote { id: id.clone(), version: 2, gone: true }]);
        assert_eq!(two.get(&id), Err(Fault::NotFound));

        let newer = Root::new(&user, "battery staple");
        assert!(matches!(two.password(&newer, &newer, &data), Err(Fault::Wrong(_))));
        two.password(&root, &newer, &data).unwrap();
        assert!(matches!(login(&wire, &user, &root, "x"), Err(Fault::Wrong(_))));
        assert!(matches!(recover(&wire, &user, &random(), &root, "x"), Err(Fault::Wrong(_))));
        let (third, opened) = recover(&wire, &user, &recovery, &root, "x").unwrap();
        assert_eq!(opened, data);
        let three = Session { wire: &wire, user: &user, token: &third.session };
        assert_eq!(three.state().unwrap().0, State::Active);
        assert!(matches!(three.erase(&newer), Err(Fault::Wrong(_))));
        three.erase(&root).unwrap();
        assert_eq!(three.state(), Err(Fault::LoggedOut));
    }
}

#[cfg(test)]
pub fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The local account server the tests use when it is running, never the real one.
#[cfg(test)]
pub fn local_server() -> Option<Net> {
    let at = std::env::var("WISP_ACCOUNT_API").unwrap_or_else(|_| "http://127.0.0.1:8801/api/account".to_string());
    assert!(at.starts_with("http://127.0.0.1:"), "tests talk to a local server only");
    let host = at.strip_prefix("http://")?.split('/').next()?.to_string();
    if std::net::TcpStream::connect(&host).is_err() {
        eprintln!("SKIPPED: no account server on {host}. Start one: site/worker/dev.sh 8801 <new folder>");
        return None;
    }
    Some(Net(at))
}
