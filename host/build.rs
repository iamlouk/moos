//! build.rs — link flags only. The machine-emulation archive
//! (kernel/arch/host/host-*.cc) is compiled by duild's bmLib edge in
//! host/duild.dhall; this script just points cargo at it and makes cargo
//! relink when the archive changes. The archive path comes from the
//! duild-generated MOOS_HOST_BM_LIB env (relative to this manifest dir);
//! standalone `cargo build` falls back to the same default path.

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
