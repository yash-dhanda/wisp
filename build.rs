//! Windows only: link the icon and version resources (assets/wisp.res, made by
//! scripts/build-windows.sh) into wisp.exe. Both MSVC's linker and lld take a .res file as is.
fn main() {
    println!("cargo:rerun-if-changed=assets/wisp.res");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
        println!("cargo:rustc-link-arg-bins={dir}/assets/wisp.res");
    }
}
