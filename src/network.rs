//! Per-profile network settings: the proxy chosen when a profile is created. Saved in the profile
//! folder as `network` (plain `key=value` lines, no password), with the proxy password kept in the
//! system's secure store. SKELETON: the desktop-core task fills in the bodies; keep these names.
#![allow(dead_code)]

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    None,
    Http,
    Socks5,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Proxy {
    pub kind: Kind,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
}

impl Proxy {
    /// A proxy that will really be used: a kind, a host and a port.
    pub fn is_on(&self) -> bool {
        self.kind != Kind::None && !self.host.is_empty() && self.port != 0
    }
}

/// The profile's saved proxy, password included. `Proxy::default()` (no proxy) when none is saved.
pub fn load(_dir: &Path) -> Proxy {
    Proxy::default()
}

/// Save the proxy in `dir`; the password goes to the secure store, not the file.
pub fn save(_dir: &Path, _proxy: &Proxy) -> std::io::Result<()> {
    Ok(())
}

/// Remove the profile's saved proxy and its stored password (called when a profile is deleted).
pub fn forget(_dir: &Path) {}

/// Try the proxy: connect, log in and open a tunnel to a public host. Milliseconds taken, or why not.
pub fn test(_proxy: &Proxy) -> Result<u32, String> {
    Err("not implemented yet".to_string())
}

/// The fields the sidebar sends: `name\tkind\thost\tport\tuser\tpass`, kind being none, http or socks5.
pub fn parse(_fields: &str) -> Result<(String, Proxy), String> {
    Err("not implemented yet".to_string())
}
