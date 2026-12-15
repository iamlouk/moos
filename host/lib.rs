//! moos-host — the moos(k) host runner: boot-load the arm64 bare-metal
//! moosk kernel image in-process on an arm64 host (the same kernel the
//! aarch64-host variant builds, linked at a host-mappable base). One
//! pthread per emulated hart, SIGPROF timeslices delivered as timer IRQs
//! through the generic host_trapframe, signal-based IPIs, a synthesized
//! DTB, an emulated virtio-9p device backed by a 9p server, and the
//! PL011 console on host stdin/stdout.
//!
//! Flat crate root, Error enum at the root, acronyms capitalized (CLI, FFI,
//! DTB, MMIO), like the other moos(k) Rust crates.
#![allow(clippy::upper_case_acronyms)]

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

/// Boot-load the arm64 bare-metal kernel in-process (temporary stub until
/// the kernel/arch/host machine emulation lands).
pub fn boot(
    _kernel_path: &std::path::Path,
    _kernel: &[u8],
    _share: &std::path::Path,
    _cpus: u32,
    _no_threads: bool,
) -> Result<(), Error> {
    Err(Error::Host(
        "moos-host: machine emulation not linked yet".into(),
    ))
}
