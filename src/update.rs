//! "A newer wisp is out": read the release list from wisp's own site and compare versions.
//!
//! This is wisp's own traffic, not a profile's: it goes direct, never through a profile's proxy,
//! and it only ever asks the one fixed address below. It sends nothing about the user or their
//! profiles. Windows only (WinHTTP, which ships with the system, so no TLS code of our own);
//! other systems skip the check. Nothing is downloaded or replaced: the Update button opens the
//! download page in the user's own browser.

pub const HOST: &str = "browser.yashnas.xyz";
pub const RELEASES_PATH: &str = "/releases.json";
/// Where the Update button sends the user (a fixed address; nothing from the network goes in it).
pub const DOWNLOAD_PAGE: &str = "https://browser.yashnas.xyz/#download";
/// How often the check repeats.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(12 * 60 * 60);
/// The releases file is tiny; anything bigger is not it.
#[cfg(any(windows, test))]
const MAX_BYTES: usize = 64 * 1024;

/// What `releases.json` says about this platform's latest build.
#[derive(Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub file: String,
    pub sha256: String,
}

/// "0.2.10" -> [0, 2, 10]. Only digits and dots: a version with anything else is not trusted.
pub fn parse_version(v: &str) -> Option<Vec<u64>> {
    let v = v.trim();
    if v.is_empty() || v.len() > 32 {
        return None;
    }
    v.split('.')
        .map(|part| if part.bytes().all(|b| b.is_ascii_digit()) { part.parse().ok() } else { None })
        .collect()
}

/// Whether `remote` is a newer version than `current`, compared number by number ("0.10" is newer
/// than "0.9", "1.0" equals "1.0.0"). Anything that is not a plain dotted version is never newer.
pub fn is_newer(remote: &str, current: &str) -> bool {
    let (Some(mut a), Some(mut b)) = (parse_version(remote), parse_version(current)) else { return false };
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

/// The `windows` entry of `releases.json`. The file name and digest must look right too: they
/// name a download, so odd ones are refused rather than passed along.
pub fn parse_releases(text: &str) -> Result<Release, String> {
    let json = crate::json::parse(text).ok_or("releases.json is not valid JSON")?;
    let win = json.get("windows").ok_or("releases.json has no windows entry")?;
    let field = |k: &str| win.get(k).and_then(|v| v.str()).ok_or(format!("releases.json: windows.{k} is missing"));
    let version = field("version")?;
    parse_version(version).ok_or("releases.json: windows.version is not a dotted number")?;
    let file = field("file")?;
    if file.is_empty() || file.len() > 128 || !file.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) || file.starts_with('.') {
        return Err("releases.json: windows.file is not a plain file name".into());
    }
    let sha256 = field("sha256")?;
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("releases.json: windows.sha256 is not a SHA-256 digest".into());
    }
    Ok(Release { version: version.trim().to_string(), file: file.to_string(), sha256: sha256.to_ascii_lowercase() })
}

/// Whether this system can check at all.
pub const fn supported() -> bool {
    cfg!(windows)
}

/// One check: the newer version, if there is one.
pub fn check() -> Result<Option<String>, String> {
    let body = fetch(HOST, RELEASES_PATH)?;
    let release = parse_releases(&body)?;
    Ok(is_newer(&release.version, env!("CARGO_PKG_VERSION")).then_some(release.version))
}

#[cfg(not(windows))]
fn fetch(_: &str, _: &str) -> Result<String, String> {
    Err("update checks are only built for Windows".into())
}

/// GET `https://host/path` with WinHTTP, direct (no proxy lookup: wisp's own traffic does not use
/// any profile's proxy, and never the system's either), 10 s per step.
#[cfg(windows)]
fn fetch(host: &str, path: &str) -> Result<String, String> {
    use windows::Win32::Networking::WinHttp::*;
    use windows_core::{HSTRING, PCWSTR};
    use std::ffi::c_void;

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle WinHTTP gave us, closed once.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let open = |h: *mut c_void, what: &str| if h.is_null() { Err(format!("WinHTTP {what} failed")) } else { Ok(Handle(h)) };
    let fail = |what: &'static str| move |e: windows_core::Error| format!("WinHTTP {what} failed: {e}");

    // SAFETY: plain WinHTTP calls on handles owned by `Handle`; buffers are our own and sized.
    unsafe {
        let session = open(
            WinHttpOpen(&HSTRING::from(concat!("wisp/", env!("CARGO_PKG_VERSION"))), WINHTTP_ACCESS_TYPE_NO_PROXY, PCWSTR::null(), PCWSTR::null(), 0),
            "open",
        )?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000).map_err(fail("timeouts"))?;
        let connection = open(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0), "connect")?;
        let request = open(
            WinHttpOpenRequest(connection.0, &HSTRING::from("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE),
            "request",
        )?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(fail("send"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(fail("receive"))?;
        let mut status = 0u32;
        let mut size = 4u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(fail("status"))?;
        if status != 200 {
            return Err(format!("the release list answered HTTP {status}"));
        }
        let mut body = Vec::new();
        loop {
            let mut chunk = [0u8; 8192];
            let mut read = 0u32;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read).map_err(fail("read"))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > MAX_BYTES {
                return Err("the release list is too big".into());
            }
        }
        String::from_utf8(body).map_err(|_| "the release list is not text".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_number_by_number() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.9"), "10 is more than 9, not less as text");
        assert!(is_newer("1.0.1", "1.0"));
        assert!(!is_newer("1.0", "1.0.0"), "missing parts are zeros");
        assert!(!is_newer("0.3.1", "0.3.1"));
        assert!(!is_newer("0.3.0", "0.3.1"));
        assert!(is_newer(" 0.4.0 ", "0.3.1"));
        for odd in ["", "x", "1..2", "1.2-beta", "v1.2", "1.2.3.", "99999999999999999999999.1"] {
            assert!(!is_newer(odd, "0.0.1"), "{odd:?} is never newer");
            assert!(!is_newer("9.9.9", odd), "{odd:?} as ours never counts");
        }
    }

    const GOOD: &str = r#"{"windows":{"version":"0.4.0","file":"wisp-0.4.0-setup.exe","sha256":"AB12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12"},"android":{"version":"9.9.9"}}"#;

    #[test]
    fn parses_the_windows_entry() {
        let r = parse_releases(GOOD).unwrap();
        assert_eq!(r.version, "0.4.0");
        assert_eq!(r.file, "wisp-0.4.0-setup.exe");
        assert_eq!(r.sha256, "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12");
    }

    #[test]
    fn refuses_odd_releases() {
        let with = |k: &str, v: &str| {
            let from = GOOD.find(&format!("\"{k}\":\"")).unwrap() + k.len() + 4;
            let to = from + GOOD[from..].find('"').unwrap();
            format!("{}{v}{}", &GOOD[..from], &GOOD[to..])
        };
        assert!(parse_releases("").is_err());
        assert!(parse_releases(r#"{"android":{}}"#).is_err());
        assert!(parse_releases(r#"{"windows":{"version":"1.0"}}"#).is_err());
        assert!(parse_releases(&with("version", "1.x")).is_err());
        assert!(parse_releases(&with("file", "../evil.exe")).is_err());
        assert!(parse_releases(&with("file", "a b.exe")).is_err());
        assert!(parse_releases(&with("sha256", "abc")).is_err());
        assert!(parse_releases(&with("sha256", &"g".repeat(64))).is_err());
    }
}
