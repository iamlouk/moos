//! build.rs — link flags only: the machine-emulation archive
//! (kernel/arch/host/host-*.cc) is built by duild's bmLib edge, so this
//! script just points cargo at it (MOOS_HOST_BM_LIB, or the same path as a
//! default for a standalone `cargo build`) and relinks when it changes.

use std::env;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let lib = env::var("MOOS_HOST_BM_LIB")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest.join("../build/host/bm/libmoos_host_bm.a"));
    let bm = lib
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.clone());
    println!("cargo:rustc-link-search=native={}", bm.display());
    println!("cargo:rustc-link-lib=static=moos_host_bm");
    println!("cargo:rerun-if-changed={}", lib.display());
}
