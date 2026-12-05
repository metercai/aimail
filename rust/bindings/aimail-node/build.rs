//! Link the napi cdylib the way Node loads it.
//!
//! A napi addon does not link `libnode`; the `napi_*` symbols are resolved by the host process at
//! `dlopen` time. macOS refuses that by default, so a plain `cargo build -p aimail-node` failed with
//! hundreds of "Undefined symbols … _napi_*" — a checkout could not build the addon the SDK loads
//! (the TS tests and `scripts/build-native.mjs` both need it). The two flags are the documented
//! napi-rs link setup, emitted only for the platform that needs them.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-cdylib-link-arg=-undefined");
        println!("cargo:rustc-cdylib-link-arg=dynamic_lookup");
    }
}
