//! The script button. Its script presses the first button of a page every 2 seconds. It runs only where the user
//! clicked the button, or on the websites of a list, which is wisp's own and the same for every profile.

use crate::{App, Profile, Res, network, share};
use std::path::{Path, PathBuf};

/// As the user gave it.
const CODE: &str = "setInterval(() => {
  document.querySelector('button[disabled]')?.removeAttribute('disabled');
  document.querySelector('button')?.click();
}, 2000);";

/// The file in the profiles' folder: "on" or "off", then one website a line.
const FILE: &str = ".script_button";
const MOST: usize = 500;

/// What `CODE` returns is kept, to stop it by. A page left in the engine's memory stops too: coming back
/// to it, wisp decides anew.
fn start() -> String {
    format!(
        "if (!globalThis.__wispPress) {{
globalThis.__wispPress = {CODE}
addEventListener('pagehide', () => {{ clearInterval(globalThis.__wispPress); globalThis.__wispPress = 0; }}, {{ once: true }});
}}"
    )
}
const STOP: &str = "clearInterval(globalThis.__wispPress); globalThis.__wispPress = 0;";

/// The website of a link or of a page's address: its host, without "www.".
pub fn host_of(link: &str) -> Option<String> {
    let link = link.trim();
    let whole = if link.contains("://") { link.to_string() } else { format!("https://{link}") };
    // An IPv6 address has colons of its own; it is kept without its brackets.
    let at = whole.split_once("://")?.1.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let v6 = at.strip_prefix('[').and_then(|rest| rest.split_once(']')).map_or(at, |(v6, _)| v6);
    if let Ok(v6) = v6.parse::<std::net::Ipv6Addr>() {
        return whole.starts_with("http").then(|| v6.to_string());
    }
    let origin = share::origin_of(&whole)?;
    let host = origin.split_once("://")?.1.split(':').next()?.trim_end_matches('.');
    let host = host.strip_prefix("www.").filter(|rest| rest.contains('.')).unwrap_or(host);
    (!host.is_empty()).then(|| host.to_string())
}

pub struct Press {
    file: PathBuf,
    /// Whether the user wants the button at all.
    pub have: bool,
    pub sites: Vec<String>,
}

impl Press {
    pub fn load(root: &Path) -> Press {
        let file = root.join(FILE);
        match network::text_kept(&file) {
            Ok(text) => {
                let text = text.unwrap_or_default();
                let mut lines = text.lines();
                let have = lines.next() != Some("off");
                Press { file, have, sites: lines.filter_map(host_of).collect() }
            }
            // Cannot be read now: it may say "off", so nothing runs.
            Err(_) => Press { file, have: false, sites: Vec::new() },
        }
    }

    /// Change it, on disk first.
    fn set(&mut self, change: impl FnOnce(&mut Press)) -> std::io::Result<()> {
        network::text_kept(&self.file)?; // one that cannot be read is not written over
        let mut new = Press { file: self.file.clone(), ..Press::load(self.file.parent().unwrap_or(Path::new(""))) };
        change(&mut new);
        let text = format!("{}\n{}\n", if new.have { "on" } else { "off" }, new.sites.join("\n"));
        network::write_atomic(&self.file, text.as_bytes(), false)?;
        *self = new;
        Ok(())
    }
}

impl App {
    /// What the sidebar shows: whether there is a button, whether it can be used on the page in front, whether
    /// the script runs there, and the list.
    pub fn press_extra(&self) -> String {
        let page = self.active.as_ref().and_then(|name| self.live.get(name));
        let can = page.and_then(Profile::page).is_some_and(|url| host_of(&url).is_some());
        format!("press:{{have:{},can:{can},runs:{},sites:{:?}}}", self.press.have, page.is_some_and(|p| p.pressing), self.press.sites)
    }

    /// Start or stop the script in the page of `name`, as the click there and the list say. `fresh`: another page
    /// has come, where nothing runs yet.
    pub fn press_page(&mut self, name: &str, fresh: bool) {
        let Some(p) = self.live.get_mut(name) else { return };
        if fresh {
            p.pressing = false;
        }
        let host = p.page().and_then(|url| host_of(&url));
        if p.pressed.as_ref().is_some_and(|(at, _)| Some(at) != host.as_ref()) {
            p.pressed = None; // it left the website where the button was clicked
        }
        let listed = host.as_ref().is_some_and(|h| self.press.sites.contains(h));
        let want = self.press.have && host.is_some() && p.pressed.as_ref().map_or(listed, |(_, on)| *on);
        if want != p.pressing {
            p.pressing = want;
            p.run_apart(&if want { start() } else { STOP.to_string() });
        }
    }

    fn press_all(&mut self) {
        for name in self.live.keys().cloned().collect::<Vec<_>>() {
            self.press_page(&name, false);
        }
    }

    /// Sidebar commands of the script button. False for one that is not.
    pub fn press_cmd(&mut self, cmd: &str, arg: &str) -> Res<bool> {
        match cmd {
            // The button.
            "press" => {
                let Some(name) = self.active.clone().filter(|_| self.press.have) else { return Ok(true) };
                if let Some(p) = self.live.get_mut(&name)
                    && let Some(host) = p.page().and_then(|url| host_of(&url))
                {
                    p.pressed = Some((host, !p.pressing));
                }
                self.press_page(&name, false);
            }
            "press_have" => {
                self.press.set(|p| p.have = arg == "1")?;
                if !self.press.have {
                    self.live.values_mut().for_each(|p| p.pressed = None);
                }
                self.press_all();
            }
            "press_add" | "press_del" => {
                let host = host_of(arg).ok_or("That is not the address of a website.")?;
                if cmd == "press_add" && !self.press.sites.contains(&host) && self.press.sites.len() >= MOST {
                    return Err(format!("The list is full: it holds {MOST} websites.").into());
                }
                self.press.set(|p| {
                    p.sites.retain(|s| *s != host);
                    if cmd == "press_add" {
                        p.sites.push(host.clone());
                        p.sites.sort();
                    }
                })?;
                // What was clicked there before gives way to what the list says now.
                self.live.values_mut().filter(|p| p.pressed.as_ref().is_some_and(|(at, _)| *at == host)).for_each(|p| p.pressed = None);
                self.press_all();
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_its_own_host_only() {
        for (link, host) in [
            ("https://www.Example.com/a?b#c", Some("example.com")), ("example.com", Some("example.com")), (" shop.example.com/x ", Some("shop.example.com")),
            ("http://127.0.0.1:8080/", Some("127.0.0.1")), ("https://www.com/", Some("www.com")), ("https://user:pw@example.com:8443/", Some("example.com")),
            ("", None), ("about:blank", None), ("https://", None), ("file:///etc/hosts", None), ("two words", None),
            ("http://[::1]:8080/a", Some("::1")), ("http://u@[2001:DB8:0::5]/", Some("2001:db8::5")), ("[::1]", Some("::1")), ("::1", Some("::1")), ("http://[::1", None), ("http://[nonsense]/", None), ("javascript:alert(1)", None), ("a\nb.com", None),
        ] {
            assert_eq!(host_of(link).as_deref(), host, "{link:?}");
        }
        assert_ne!(host_of("https://example.com.evil.test"), host_of("https://example.com"));
        assert_ne!(host_of("https://shop.example.com"), host_of("https://example.com"));
    }

    #[test]
    fn the_choice_and_the_list_are_kept() {
        let root = std::env::temp_dir().join(format!("wisp-press-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut p = Press::load(&root);
        assert!(p.have && p.sites.is_empty(), "there from the start, and runs nowhere");
        p.set(|p| p.sites = vec!["a.example".into(), "b.example".into()]).unwrap();
        p.set(|p| p.have = false).unwrap();
        let again = Press::load(&root);
        assert!(!again.have && again.sites == ["a.example", "b.example"]);
        // A folder in its place cannot be read as a file: nothing runs, and nothing is written over it.
        std::fs::remove_file(root.join(FILE)).unwrap();
        std::fs::create_dir(root.join(FILE)).unwrap();
        let mut odd = Press::load(&root);
        assert!(!odd.have && odd.set(|p| p.have = true).is_err() && !odd.have);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_code_is_as_it_was_given() {
        assert!(start().contains("setInterval(() => {\n  document.querySelector('button[disabled]')?.removeAttribute('disabled');\n  document.querySelector('button')?.click();\n}, 2000);"));
    }
}
