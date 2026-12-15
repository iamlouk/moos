//! moos-wasm — the moos(k) WebAssembly engine: `no_std`+`alloc` lib (flat crate
//! root, no src/) plus a std host CLI; the kernel links the staticlib.

#![allow(dead_code)]
// project style: acronyms fully capitalized (JIT, WASM, WASI), not clippy default
#![allow(clippy::upper_case_acronyms)]
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

pub mod arch;
pub mod binary;
pub mod bytecode;
pub mod interp;
// also compiled under `test` so host unit tests can exercise KernelWASI with
// mock ops (the allocator/panic handler inside stay kernel-build-only)
pub mod jit;
#[cfg(any(feature = "kernel", test))]
pub mod kernel;
pub mod math;
pub mod validate;
pub mod wasi;
pub mod wasi2;

use alloc::string::String;
use core::fmt::Display;

use interp::Trap;

/// Engine error type.
#[derive(Debug)]
pub enum Error {
    /// Malformed binary (bad magic, LEB128, section layout, UTF-8 names, ...).
    Decode(String),
    /// Module failed spec validation.
    Validate(String),
    /// Runtime trap while executing — kills the guest instance, never the host.
    Trap(Trap),
    /// Host-side error (WASI calls, imports/linking, ...).
    Host(String),
    /// `proc_exit` — unwinds the guest with this exit code (not a failure).
    Exit(u32),
}

impl Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::Decode(msg) => write!(f, "decode error: {}", msg),
            Error::Validate(msg) => write!(f, "validation error: {}", msg),
            Error::Trap(trap) => write!(f, "trap: {}", trap),
            Error::Host(msg) => write!(f, "host error: {}", msg),
            Error::Exit(code) => write!(f, "exit {}", code),
        }
    }
}

impl From<Trap> for Error {
    fn from(trap: Trap) -> Self {
        Error::Trap(trap)
    }
}
