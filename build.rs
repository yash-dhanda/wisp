//! Every system: the big list of ad and tracker hosts, shared with the Android app, as sorted 64-bit
//! hashes for `rules.rs`: 0.7 MB instead of 1.9, and nothing to read at the start.
//! Windows only: link the icon and version resources (assets/wisp.res, made by
//! scripts/build-windows.sh) into wisp.exe. Both MSVC's linker and lld take a .res file as is.
use std::{env, fs, path::Path};

const ADLIST: &str = "android/app/src/main/assets/adlist.txt";

/// FNV-1a. `rules.rs` has the same.
fn hash(host: &str) -> u64 {
    host.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

fn main() {
    println!("cargo:rerun-if-changed={ADLIST}");
    let root = env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let text = fs::read_to_string(Path::new(&root).join(ADLIST)).expect("the ad list is in the repo");
    let mut all: Vec<u64> = text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(hash).collect();
    all.sort_unstable();
    let bytes: Vec<u8> = all.iter().flat_map(|h| h.to_le_bytes()).collect();
    let out = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    fs::write(Path::new(&out).join("adlist.bin"), bytes).expect("OUT_DIR can be written to");

    println!("cargo:rerun-if-changed=assets/wisp.res");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-arg-bins={root}/assets/wisp.res");
    }
}
