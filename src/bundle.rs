//! One profile as a file, to move it to another device: the zip Android writes and reads
//! (`ProfileBundle.kt`). Settings, history, device look and proxy address. No logins and no proxy
//! password. Entry names are looked up in a fixed list, never used as paths.

use super::{App, Res};
use crate::{fingerprint, library, network, share, userscripts::js_string};
use std::{collections::BTreeMap, fs, io::Write, path::PathBuf};

/// The settings as Android names them. `zoom` is in percent there and a factor here.
const TEXTS: [&str; 6] = ["ua", "lang", "tz", "tz_auto", "rtc", "geo"];
const ENTRY_MAX: usize = 1 << 20;
const ENTRIES_MAX: usize = 32;
const FILE_MAX: usize = 8 * 1024 * 1024;
const NOT_OURS: &str = "This is not a wisp profile file.";

type Entries = BTreeMap<String, Vec<u8>>;

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &b| (0..8).fold(crc ^ u32::from(b), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
}

/// A zip with its entries stored as they are.
fn zip(entries: &Entries) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let at = out.len() as u32;
        // Version needed, flags, method (stored), time, date (1980-01-01), CRC, both sizes, name and extra length.
        let mut head = Vec::new();
        for v in [20u16, 0, 0, 0, 0x21] {
            head.extend(v.to_le_bytes());
        }
        for v in [crc32(data), data.len() as u32, data.len() as u32] {
            head.extend(v.to_le_bytes());
        }
        head.extend((name.len() as u16).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(data);
        central.extend(b"PK\x01\x02");
        central.extend(20u16.to_le_bytes());
        central.extend(&head);
        central.extend([0u8; 10]); // comment length, disk, attributes
        central.extend(at.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let (at, size, count) = (out.len() as u32, central.len() as u32, entries.len() as u16);
    out.extend(central);
    out.extend(b"PK\x05\x06");
    out.extend([0u8; 4]);
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// The entries of a zip, stored or deflated, read from its directory. None for what is not one of ours.
fn unzip(bytes: &[u8]) -> Option<Entries> {
    let short = |at: usize| Some(usize::from(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?)));
    let long = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize);
    let end = (0..=bytes.len().checked_sub(22)?).rev().take(1 << 16).find(|&i| bytes[i..].starts_with(b"PK\x05\x06"))?;
    let (count, mut at) = (short(end + 10)?, long(end + 16)?);
    if count > ENTRIES_MAX {
        return None;
    }
    let mut out = Entries::new();
    for _ in 0..count {
        if !bytes.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (method, packed, size) = (short(at + 10)?, long(at + 20)?, long(at + 24)?);
        let (name_len, extra, comment, local) = (short(at + 28)?, short(at + 30)?, short(at + 32)?, long(at + 42)?);
        let name = std::str::from_utf8(bytes.get(at + 46..at + 46 + name_len)?).ok()?;
        if !bytes.get(local..)?.starts_with(b"PK\x03\x04") || size > ENTRY_MAX {
            return None;
        }
        let start = local + 30 + short(local + 26)? + short(local + 28)?;
        let data = bytes.get(start..start.checked_add(packed)?)?;
        let data = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, ENTRY_MAX).ok()?,
            _ => return None,
        };
        if data.len() != size {
            return None;
        }
        out.insert(name.to_string(), data);
        at += 46 + name_len + extra + comment;
    }
    Some(out)
}

impl App {
    /// Sidebar commands of this file. False for a command that is not one of them.
    pub fn bundle_cmd(&mut self, cmd: &str, arg: &str) -> bool {
        let done = match cmd {
            "bundle_export" => self.bundle_export(arg),
            "bundle_import" => self.bundle_import(arg),
            _ => return false,
        };
        let (key, text) = match done {
            Ok(note) => ("done", note),
            Err(e) => ("error", e.to_string()),
        };
        let _ = self.ui.evaluate_script(&format!("bundled({{{key}:{}}})", js_string(&text)));
        true
    }

    /// Where saved files go: Downloads, or inside the folder of a test.
    fn bundle_dir(&self) -> PathBuf {
        if self.root != super::data_root() {
            return self.root.join(".downloads");
        }
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        PathBuf::from(home.unwrap_or_default()).join("Downloads")
    }

    fn bundle_entries(&self, name: &str) -> Res<Entries> {
        let dir = self.root.join(name);
        if !super::valid_name(name) || !dir.is_dir() {
            return Err(format!("There is no profile named {name}.").into());
        }
        let text = |file: &str| fs::read_to_string(dir.join(file)).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        let mut out = Entries::new();
        let mut put = |entry: &str, data: Vec<u8>| out.insert(entry.to_string(), data);
        put("name", name.into());
        put("fp_seed", fingerprint::seed(&dir)?.to_vec());
        let url = self.live.get(name).and_then(|p| p.address()).filter(|u| share::origin_of(u).is_some());
        if let Some(url) = url.or_else(|| text("last_url")) {
            put("last_url", url.into_bytes());
        }
        let history: Vec<String> = self.history(name).iter().map(|(url, title)| format!("{url}\t{}", title.split_whitespace().collect::<Vec<_>>().join(" "))).collect();
        if !history.is_empty() {
            put("history", history.join("\n").into_bytes());
        }
        if let Some(zoom) = text("zoom").and_then(|z| z.parse::<f64>().ok()).map(|z| (z * 100.0).round()).filter(|z| *z != 100.0) {
            put("zoom", format!("{zoom:.0}").into_bytes());
        }
        for file in TEXTS {
            if let Some(value) = text(file) {
                put(file, value.into_bytes());
            }
        }
        if self.pinned.contains(name) {
            put(Self::PINNED, Vec::new());
        }
        if self.lite.contains(name) {
            put(Self::LITE, Vec::new());
        }
        if network::locked(&dir) {
            put(network::LOCK, Vec::new());
            let proxy = network::settings(&dir);
            if proxy.is_on() {
                let line = [proxy.kind.word(), &proxy.host, &proxy.port.to_string(), &proxy.user].join("\t");
                put("proxy", line.into_bytes());
            }
        }
        Ok(out)
    }

    fn bundle_export(&mut self, name: &str) -> Res<String> {
        let bytes = zip(&self.bundle_entries(name)?);
        let dir = self.bundle_dir();
        fs::create_dir_all(&dir)?;
        // Never over a file that is there.
        for n in 1..1000 {
            let file = if n == 1 { format!("wisp-{name}.zip") } else { format!("wisp-{name}-{n}.zip") };
            match fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&file)) {
                Ok(mut open) => {
                    open.write_all(&bytes)?;
                    return Ok(format!("Saved {file} in Downloads. It holds settings and history, not logins. To send the logins too, share a link."));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err("There are too many files of this profile in Downloads.".into())
    }

    /// Make a profile from such a file, sent by the sidebar in base64.
    fn bundle_import(&mut self, data: &str) -> Res<String> {
        let bytes = Some(data).filter(|d| d.len() <= FILE_MAX / 3 * 4 + 4).and_then(network::unbase64).ok_or(NOT_OURS)?;
        let got = unzip(&bytes).filter(|g| g.contains_key("fp_seed") || g.contains_key("name")).ok_or(NOT_OURS)?;
        let text = |entry: &str| got.get(entry).and_then(|b| std::str::from_utf8(b).ok()).map(str::trim).unwrap_or_default();
        let fields: Vec<&str> = text("proxy").split('\t').collect();
        let proxy = (fields.len() == 4).then(|| network::parse_proxy(&format!("{}\t", fields.join("\t"))).ok()).flatten().unwrap_or_default();
        let shared = share::Shared {
            name: Some(text("name")).filter(|n| super::valid_name(n)).unwrap_or("imported").to_string(),
            texts: ["last_url", "zoom"].into_iter().map(|k| (k.to_string(), text(k).to_string())).filter(|(_, v)| !v.is_empty()).collect(),
            pinned: got.contains_key(Self::PINNED),
            lite: got.contains_key(Self::LITE),
            seed: got.get("fp_seed").and_then(|s| <[u8; 16]>::try_from(s.as_slice()).ok()),
            // One that had a proxy never goes direct, whether or not the proxy can be read.
            locked: got.contains_key(network::LOCK) || got.contains_key("proxy"),
            proxy,
            ..share::Shared::default()
        };
        let name = self.share_adopt(&shared)?;
        let dir = self.root.join(&name);
        // Kept as they came, so that they are still there when the profile moves on.
        for file in TEXTS {
            let value = text(file);
            if (1..=256).contains(&value.len()) && !value.chars().any(char::is_control) {
                fs::write(dir.join(file), value)?;
            }
        }
        library::keep_history(&dir, text("history"))?;
        let mut note = format!("Imported as {name}. It starts signed out.");
        if shared.locked && !shared.proxy.is_on() {
            note.push_str(" Its proxy did not come along, so it opens nothing until you set one in its Network settings, or choose None there.");
        } else if !shared.proxy.user.is_empty() {
            note.push_str(" Its proxy needs the password again (Network).");
        }
        if !cfg!(target_os = "macos") && TEXTS.iter().any(|f| !text(f).is_empty()) {
            note.push_str(" The browser identity, language, timezone, location and WebRTC settings it had are not used on a computer.");
        }
        Ok(note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Laid out as `java.util.zip.ZipOutputStream` does it: deflated, sizes after the data (bit 3).
    const ANDROID: &str = "UEsDBBQACAAIAFouIV4AAAAAAAAAAAAAAAAEAAAAbmFtZSvPLC4AAFBLBwif7L3EBgAAAAQAAABQSwECFAMUAAgACABaLiFen+y9xAYAAAAEAAAABAAAAAAAAAAAAAAAgAEAAAAAbmFtZVBLBQYAAAAAAQABADIAAAA4AAAAAAA=";

    #[test]
    fn a_zip_reads_back_and_androids_deflated_one_opens() {
        let entries: Entries = [("name".to_string(), b"work".to_vec()), ("pinned".to_string(), Vec::new())].into();
        assert_eq!(unzip(&zip(&entries)), Some(entries));
        assert_eq!(unzip(&network::unbase64(ANDROID).unwrap()).unwrap()["name"], b"wisp");
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(unzip(b"PK\x05\x06 not a zip at all, only its end mark"), None);
    }
}
