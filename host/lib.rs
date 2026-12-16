//! moos-host — boot-loads the arm64 bare-metal moosk kernel image in-process
//! on an arm64 host: the SAME binary QEMU boots (linked with --emit-relocs),
//! loaded at a host-mappable RAM base and run natively — one pthread per
//! emulated hart, SIGPROF timeslices delivered as timer IRQs at any
//! instruction boundary, signal IPIs, EL1 sysregs/privileged instructions
//! emulated from SIGILL, device MMIO from SIGSEGV. The machine differs from
//! QEMU only in the synthesized DTB (console on stdin/stdout, hostfs by
//! default, virtio-9p with --9p).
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
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Host(msg) => write!(f, "host error: {}", msg),
            Error::Io(e) => write!(f, "io error: {}", e),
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
    );
}

/// Runtime address of kernel symbol `name`, which must lie inside the emulated
/// RAM: the runner dereferences it in this process.
fn ram_slot(k: &elf::Kernel, m: &dtb::Machine, name: &str, len: u64) -> Result<u64, Error> {
    let addr = k
        .addr(name)
        .ok_or_else(|| Error::Host(format!("kernel image has no {name} symbol")))?;
    if addr < m.ram_base || addr + len > m.ram_base + m.ram_size {
        return Err(Error::Host(format!(
            "kernel symbol {name} at {addr:#x} is outside the emulated RAM"
        )));
    }
    Ok(addr)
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
    let k = elf::Kernel::open(kernel, &m).map_err(Error::Host)?;
    let image = k.load().map_err(Error::Host)?;
    let user = dtb::user_window().map_err(Error::Host)?;
    // The guest kernel has no MMU to switch, so user pages are mapped by this
    // process: hand the loaded image the runner's backend before boot.
    let slot = ram_slot(&k, &m, "user_pages", size_of::<u64>() as u64)?;
    unsafe {
        *(slot as *mut *const c_void) = moos_host_bm_user_pages();
    }
    // Darwin zeroes x18 on signal resume, so the runner needs the guest's
    // restartable trap-entry sp guard (trap_entry.S) to re-enter it instead of
    // resuming inside it: resolve it from the symbol table, never guess.
    let guard_lo = ram_slot(&k, &m, "trap_sp_guard_begin", 1)?;
    let guard_hi = ram_slot(&k, &m, "trap_sp_guard_end", 1)?;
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
    // the guest powers off via PSCI; a runner failure aborts the process
    unsafe {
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
        );
    }
    Ok(())
}
