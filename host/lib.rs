//! moos-host — the moos(k) host runner: boot-load the arm64 bare-metal
//! moosk kernel image in-process on an arm64 host. The SAME kernel binary
//! QEMU boots (aarch64-qemu variant, linked with --emit-relocs) is loaded at
//! a host-mappable RAM base (macOS arm64: MAP_FIXED only >= 1 TiB) and runs
//! natively — one pthread per emulated hart, SIGPROF timeslices delivered as
//! timer IRQs at any instruction boundary, signal IPIs, EL1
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
    fn moos_host_bm_user_pages() -> *const c_void;
    fn moos_host_bm_boot(
        entry: u64,
        dtb: *const c_void,
        dtb_len: usize,
        ncpus: u32,
        threaded: i32,
        share_dir: *const c_char,
        share_len: usize,
        use_9p: i32,
        guard_lo: u64,
        guard_hi: u64,
    ) -> i32;
}

/// The guest's trap-entry sp guard window `[begin, end)` as runtime addresses.
fn guard_range(kernel: &[u8], m: &dtb::Machine) -> Result<(u64, u64), Error> {
    let sym = |name: &str| {
        elf::symbol_addr(kernel, m, name)
            .ok_or_else(|| Error::Host(format!("kernel image has no {} symbol", name)))
    };
    // the boot call validates the window against the emulated RAM
    Ok((sym("trap_sp_guard_begin")?, sym("trap_sp_guard_end")?))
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
    // Both backends serve `share` by path, so a bad one would only surface as
    // an unexplained failure of every guest file operation: refuse it here.
    let md =
        std::fs::metadata(share).map_err(|e| Error::Host(format!("{}: {}", share.display(), e)))?;
    if !md.is_dir() {
        return Err(Error::Host(format!("{}: not a directory", share.display())));
    }
    let m = dtb::machine();
    let ram_base = unsafe { moos_host_bm_map_ram() };
    if ram_base == 0 {
        return Err(Error::Host("mapping emulated RAM failed".into()));
    }
    let image = elf::load(kernel, &m).map_err(Error::Host)?;
    let user = dtb::user_window().map_err(Error::Host)?;
    // The guest kernel has no MMU to switch, so user pages are mapped by
    // this process: hand the loaded image the runner's backend before boot.
    let slot = elf::symbol_addr(kernel, &m, "user_pages")
        .ok_or_else(|| Error::Host("kernel image has no user_pages symbol".into()))?;
    unsafe {
        *(slot as *mut *const c_void) = moos_host_bm_user_pages();
    }
    // Darwin zeroes x18 on signal resume, so the runner needs the guest's
    // restartable trap-entry sp guard (trap_entry.S) to re-enter it instead of
    // resuming inside it: resolve it from the symbol table, never guess.
    let (guard_lo, guard_hi) = guard_range(kernel, &m)?;
    let blob = dtb::DtbBuilder::new().build(&m, cpus, use_9p, bootargs, user);
    // start.S takes the DTB in x0 at the RAM base, i.e. below the kernel image
    if blob.len() as u64 > image.image_start - ram_base {
        return Err(Error::Host(
            "device tree does not fit below the kernel".into(),
        ));
    }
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
            image.entry,
            ram_base as *const c_void,
            blob.len(),
            cpus,
            if no_threads { 0 } else { 1 },
            share_str.as_ptr() as *const c_char,
            share_str.len(),
            if use_9p { 1 } else { 0 },
            guard_lo,
            guard_hi,
        )
    };
    if rc < 0 {
        return Err(Error::Host(format!("boot failed: {}", rc)));
    }
    Ok(())
}
