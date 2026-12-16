//! build.rs — link flags only. The machine-emulation archive
//! (kernel/arch/host/host-*.cc) is compiled by duild's bmLib edge in
//! host/duild.dhall; this script just points cargo at it and makes cargo
//! relink when the archive changes.

use std::env;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let bm = manifest.join("../build/host/bm");
    let lib = bm.join("libmoos_host_bm.a");
    println!("cargo:rustc-link-search=native={}", bm.display());
    println!("cargo:rustc-link-lib=static=moos_host_bm");
    println!("cargo:rerun-if-changed={}", lib.display());
}
