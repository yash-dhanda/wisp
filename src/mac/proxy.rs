//! Per-profile proxy on macOS: WebKit takes a proxy per website data store (macOS 14 and newer).
//! STUB: the mac-proxy task fills this in. Keep this signature.

use crate::network::Proxy;

/// Give the data store with identifier `id` the proxy in `proxy`. Called on the main thread right
/// before that profile's webview is built, so the first connection already uses it.
pub fn apply(_id: &[u8; 16], _proxy: &Proxy) -> Result<(), String> {
    Ok(())
}
