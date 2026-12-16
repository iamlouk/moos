//! moos-host — the moos(k) host runner: boot-load the arm64 bare-metal
//! moosk kernel image in-process on an arm64 host. The SAME kernel binary
//! QEMU boots (aarch64-qemu variant, linked with --emit-relocs) is loaded at
//! a host-mappable RAM base (macOS arm64: MAP_FIXED only >= 1 TiB) and runs
//! natively — one pthread per emulated hart, SIGPROF timeslices delivered as
//! timer IRQs through the generic host_trapframe, signal IPIs, EL1
//! sysregs/privileged instructions emulated from SIGILL, device MMIO from
//! SIGSEGV. The machine differs from QEMU only in the synthesized DTB: console
//! on host stdin/stdout, direct hostfs device by default, virtio-9p with
//! --9p.
//!
//! Flat crate root, Error enum at the root, acronyms capitalized (CLI, FFI,
//! DTB, MMIO), like the other moos(k) Rust crates.
#![allow(clippy::upper_case_acronyms)]

pub mod dtb;
pub mod elf;
pub mod p9fs;
pub mod p9pass;
pub mod p9proto;
pub mod p9srv;

use std::ffi::{c_char, c_void};
use std::path::Path;

/// Runner error type.
#[derive(Debug)]
pub enum Error {
    /// Host-side I/O or usage error.
    Host(String),
    /// The kernel image could not be read.
    Io(std::io::Error),
    /// The guest kernel powered off with this exit code (not a failure; the
    /// CLI turns it into the process exit code).
    Exit(u32),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Host(msg) => write!(f, "host error: {}", msg),
            Error::Io(e) => write!(f, "io error: {}", e),
            Error::Exit(code) => write!(f, "exit {}", code),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

extern "C" {
    fn moos_host_bm_map_ram() -> u64;
    fn moos_host_bm_boot(
        entry: u64,
        dtb: *const c_void,
        dtb_len: usize,
        ncpus: u32,
        threaded: i32,
        share_dir: *const c_char,
        share_len: usize,
        use_9p: i32,
    ) -> i32;
}

/// Boot-load the kernel image in-process. `kernel` are the raw ELF bytes of
/// the aarch64-qemu kernel binary; the synthesized DTB selects the host
/// machine (host-console + hostfs by default, virtio-9p with `use_9p`).
pub fn boot(
    kernel: &[u8],
    share: &Path,
    cpus: u32,
    no_threads: bool,
    use_9p: bool,
    bootargs: Option<&str>,
) -> Result<(), Error> {
    let m = dtb::machine();
    let ram_base = unsafe { moos_host_bm_map_ram() };
    if ram_base == 0 {
        return Err(Error::Host("mapping emulated RAM failed".into()));
    }
    // load delta: the kernel is linked at 0x40200000 inside RAM at 0x40000000
    // (QEMU virt); loaded at ram_base + (link - 0x40000000)
    let delta = ram_base.wrapping_sub(m.ram_link_base);
    let entry = elf::load(kernel, ram_base, delta).map_err(Error::Host)?;
    let blob = dtb::DtbBuilder::new().build(&m, cpus, use_9p, bootargs);
    // the dtb sits at the RAM base (start.S takes it in x0)
    unsafe {
        std::ptr::copy_nonoverlapping(blob.as_ptr(), ram_base as *mut u8, blob.len());
    }
    let share_str = share
        .to_str()
        .ok_or_else(|| Error::Host("share path not utf8".into()))?;
    if use_9p {
        p9srv::init(share).map_err(Error::Host)?;
    }
    let rc = unsafe {
        moos_host_bm_boot(
            entry,
            ram_base as *const c_void,
            blob.len(),
            cpus,
            if no_threads { 0 } else { 1 },
            share_str.as_ptr() as *const c_char,
            share_str.len(),
            if use_9p { 1 } else { 0 },
        )
    };
    if rc < 0 {
        return Err(Error::Host(format!("boot failed: {}", rc)));
    }
    Ok(())
}
