//! Which browser, language, time zone and WebRTC a profile's pages see, besides its device look
//! (`fingerprint`). Kept as on Android, one small file each in the profile's folder, so a shared profile
//! and the account carry them between the two. macOS sets them; elsewhere they are only passed along.
//!
//! An empty file means "set to the default here", which is not the same as no file: nothing was ever
//! chosen here, and what the account has stays (`record::merge`).

use crate::{fingerprint, http, json, network, userscripts::js_string};
use std::{fs, io, path::Path};

/// `ua`, `lang` and `tz` are chosen; `tz_auto` and `geo` are found at the proxy's exit; `rtc` is "off".
pub const FILES: [&str; 6] = ["ua", "lang", "tz", "tz_auto", "rtc", "geo"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// "" WebKit's own, or "chrome", "windows", "linux".
    pub ua: String,
    pub lang: String,
    /// "" the Mac's, "auto" the proxy's exit (`tz_auto`), or a name like Europe/Paris.
    pub tz: String,
    pub tz_auto: String,
    pub rtc: String,
    /// "lat,lon" of the proxy's exit.
    pub geo: String,
}

/// A zone name: safe to put in a script, and one this system knows.
fn zone(s: &str) -> bool {
    let word = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b));
    s.len() <= 64 && s.split('/').count() <= 3 && s.split('/').all(word) && (cfg!(windows) || Path::new("/usr/share/zoneinfo").join(s).is_file())
}

fn geo(s: &str) -> Option<(f64, f64)> {
    let (lat, lon) = s.split_once(',')?;
    let (lat, lon): (f64, f64) = (lat.parse().ok()?, lon.parse().ok()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

/// Whether `value` may be in the file `key`. What is not may come from another device, and counts as unset.
pub fn valid(key: &str, value: &str) -> bool {
    match key {
        "ua" => ["chrome", "windows", "linux"].contains(&value),
        "lang" => {
            let (short, region) = value.split_once('-').map_or((value, None), |(a, b)| (a, Some(b)));
            (2..=3).contains(&short.len()) && short.bytes().all(|b| b.is_ascii_lowercase()) && region.is_none_or(|r| (2..=4).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphabetic()))
        }
        "tz" => value == "auto" || zone(value),
        "tz_auto" => zone(value),
        "rtc" => value == "off",
        "geo" => geo(value).is_some(),
        _ => false,
    }
}

impl Look {
    fn fields(&mut self) -> [&mut String; 6] {
        [&mut self.ua, &mut self.lang, &mut self.tz, &mut self.tz_auto, &mut self.rtc, &mut self.geo]
    }

    pub fn read(dir: &Path) -> Look {
        let mut look = Look::default();
        for (file, field) in FILES.into_iter().zip(look.fields()) {
            *field = fs::read_to_string(dir.join(file)).ok().map(|t| t.trim().to_string()).filter(|t| valid(file, t)).unwrap_or_default();
        }
        look
    }

    /// Only what differs from what is there is written, so that a file comes only with a choice.
    pub fn save(mut self, dir: &Path) -> io::Result<()> {
        let mut old = Look::read(dir);
        for ((file, new), old) in FILES.into_iter().zip(self.fields()).zip(old.fields()) {
            if new != old {
                network::write_atomic(&dir.join(file), new.as_bytes(), false)?;
            }
        }
        Ok(())
    }

    /// The zone pages are to see, if not the Mac's.
    fn zone(&self) -> Option<&str> {
        Some(if self.tz == "auto" { &self.tz_auto } else { &self.tz }).filter(|z| zone(z)).map(String::as_str)
    }
}

/// The User-Agent header and `navigator.userAgent`, None for WebKit's own.
pub fn user_agent(ua: &str) -> Option<String> {
    let os = match ua {
        "chrome" => "Macintosh; Intel Mac OS X 10_15_7",
        "windows" => "Windows NT 10.0; Win64; x64",
        "linux" => "X11; Linux x86_64",
        _ => return None,
    };
    // The iPhone app says the same version: neither has a Chrome of its own to read one from.
    Some(format!("Mozilla/5.0 ({os}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36"))
}

const GPU_WINDOWS: [(&str, &str); 5] = [
    ("Google Inc. (NVIDIA)", "ANGLE (NVIDIA, NVIDIA GeForce GTX 1660 SUPER Direct3D11 vs_5_0 ps_5_0, D3D11)"),
    ("Google Inc. (NVIDIA)", "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)"),
    ("Google Inc. (Intel)", "ANGLE (Intel, Intel(R) UHD Graphics 620 Direct3D11 vs_5_0 ps_5_0, D3D11)"),
    ("Google Inc. (Intel)", "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)"),
    ("Google Inc. (AMD)", "ANGLE (AMD, AMD Radeon RX 580 Series Direct3D11 vs_5_0 ps_5_0, D3D11)"),
];
const GPU_LINUX: [(&str, &str); 3] = [
    ("Google Inc. (Intel)", "ANGLE (Intel, Mesa Intel(R) UHD Graphics 620 (KBL GT2), OpenGL 4.6)"),
    ("Google Inc. (NVIDIA Corporation)", "ANGLE (NVIDIA Corporation, NVIDIA GeForce GTX 1660/PCIe/SSE2, OpenGL 4.5.0)"),
    ("Google Inc. (AMD)", "ANGLE (AMD, AMD Radeon RX 580 Series (polaris10, LLVM 15.0.7, DRM 3.49, 6.1.0), OpenGL 4.6)"),
];

/// A function of its own for each, so one that cannot apply stops only itself.
fn piece(body: &str) -> String {
    format!("(()=>{{try{{{body}}}catch(e){{}}}})();")
}

/// The script for a profile's pages, after its `fingerprint`'s, or None when nothing changes. Android's
/// (`Persona.kt`), to the letter where it can be. `proxied`: WebRTC then goes whatever was chosen.
pub fn script(look: &Look, seed: &[u8; 16], proxied: bool) -> Option<String> {
    let word = |i: usize| u32::from_le_bytes([seed[4 * i], seed[4 * i + 1], seed[4 * i + 2], seed[4 * i + 3]]);
    let mut pieces = String::new();
    if !look.lang.is_empty() {
        let lang = js_string(&look.lang);
        let short = look.lang.split('-').next().unwrap_or_default();
        let list = if short == look.lang { format!("[{lang}]") } else { format!("[{lang},{}]", js_string(short)) };
        pieces += &piece(&format!("const A=Object.freeze({list});def(Navigator.prototype,'language',{lang});def(Navigator.prototype,'languages',A);"));
    }
    if look.ua == "windows" || look.ua == "linux" {
        let windows = look.ua == "windows";
        let gpus: &[(&str, &str)] = if windows { &GPU_WINDOWS } else { &GPU_LINUX };
        let (vendor, renderer) = gpus[(word(3) >> 8) as usize % gpus.len()];
        let platform = if windows { "Win32" } else { "Linux x86_64" };
        pieces += &piece(&format!("const PLATFORM='{platform}',VENDOR={},RENDERER={};{}", js_string(vendor), js_string(renderer), include_str!("persona/desktop.js")));
        pieces += &piece(include_str!("persona/plugins.js"));
    }
    if !look.ua.is_empty() {
        pieces += &piece("def(Navigator.prototype,'vendor','Google Inc.');");
    }
    if let Some(zone) = look.zone() {
        pieces += &piece(&format!("const ZONE={};{}", js_string(zone), include_str!("persona/tz.js")));
    }
    if look.tz == "auto"
        && let Some((lat, lon)) = geo(&look.geo)
    {
        // Moved a little per profile, so that two profiles are not at one spot.
        let moved = |at: f64, w: u32, most: f64| (at + (f64::from(w & 0xffff) / 65535.0 - 0.5) * 0.04).clamp(-most, most);
        pieces += &piece(&format!("const LA={:.5},LO={:.5};{}", moved(lat, word(2), 90.0), moved(lon, word(3), 180.0), include_str!("persona/geo.js")));
    }
    if look.rtc == "off" || proxied {
        pieces += &piece("for(const n of Object.getOwnPropertyNames(window))if(/^(webkit)?RTC/.test(n))try{delete window[n]}catch(e){}");
    }
    (!pieces.is_empty()).then(|| format!("(()=>{{{}{pieces}}})();", include_str!("persona/helpers.js")))
}

/// Where a proxy comes out.
#[derive(Debug, PartialEq)]
pub struct Exit {
    pub zone: String,
    /// "lat,lon", or "".
    pub geo: String,
}

fn parse_exit(body: &str) -> Option<Exit> {
    let all = json::parse(body)?;
    let zone = all.get("timezone")?.get("id")?.str().filter(|z| zone(z))?.to_string();
    let geo = all.get("latitude").and_then(json::Json::num).zip(all.get("longitude").and_then(json::Json::num));
    let geo = geo.map(|(lat, lon)| format!("{lat:.4},{lon:.4}")).filter(|g| valid("geo", g)).unwrap_or_default();
    Some(Exit { zone, geo })
}

/// Ask a public address service, through the proxy, where it comes out: the service sees the proxy's address,
/// never this computer's. Android asks the same one. Blocks.
pub fn exit(proxy: &network::Proxy) -> Result<Exit, String> {
    if !proxy.is_on() {
        return Err("No proxy.".to_string());
    }
    let r = http::send(proxy, &http::Request { method: "GET", url: "https://ipwho.is/", headers: &[("Accept", "application/json")], body: b"", most: 16_384 })?;
    parse_exit(&String::from_utf8_lossy(&r.body)).ok_or_else(|| "The address service gave no timezone for this proxy.".to_string())
}

/// The profile's script with what it needs from its folder.
pub fn script_of(dir: &Path, proxied: bool) -> io::Result<Option<String>> {
    Ok(script(&Look::read(dir), &fingerprint::seed(dir)?, proxied))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_kept_as_android_keeps_them_and_a_script_made_of_them() {
        let dir = std::env::temp_dir().join(format!("wisp-identity-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(script_of(&dir, false).unwrap(), None, "nothing chosen, nothing injected");
        assert!(script_of(&dir, true).unwrap().unwrap().contains("RTC"), "a proxy takes WebRTC");
        let look = Look { ua: "windows".into(), lang: "de-DE".into(), tz: "auto".into(), tz_auto: "Europe/Paris".into(), rtc: "off".into(), geo: "48.8500,2.3500".into() };
        look.clone().save(&dir).unwrap();
        assert_eq!(Look::read(&dir), look);
        let js = script_of(&dir, false).unwrap().unwrap();
        for part in ["const PLATFORM='Win32'", "const ZONE=\"Europe/Paris\"", "[\"de-DE\",\"de\"]", "const LA=48.8", "webkit)?RTC"] {
            assert!(js.contains(part), "{part}");
        }
        Look::default().save(&dir).unwrap();
        assert_eq!(Look::read(&dir), Look::default());
        assert_eq!(fs::read_to_string(dir.join("ua")).unwrap(), "", "an empty file: chosen to be the default");
        fs::write(dir.join("tz"), "x';alert(1)//").unwrap();
        assert_eq!(Look::read(&dir).tz, "", "what another device wrote is checked");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_exit_is_read_from_what_the_service_says() {
        let said = r#"{"ip":"203.0.113.9","success":true,"latitude":48.85661,"longitude":2.35222,"timezone":{"id":"Europe/Paris","abbr":"CET"}}"#;
        assert_eq!(parse_exit(said), Some(Exit { zone: "Europe/Paris".into(), geo: "48.8566,2.3522".into() }));
        assert_eq!(parse_exit(r#"{"success":false}"#), None);
        assert!(exit(&network::Proxy::default()).is_err(), "never asked without a proxy");
    }
}
