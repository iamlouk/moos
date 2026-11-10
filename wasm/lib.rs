//! moos-wasm — the moos(k) WebAssembly engine: `no_std`+`alloc` lib (flat crate
//! root, big enums+match, embedder provides the allocator); std host CLI
//! `moos-wasm`; kernel C API in `ffi` (cbindgen header).

#![allow(dead_code)]
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

pub mod arch;
pub mod binary;
pub mod bytecode;
pub mod ffi;
pub mod interp;
// also compiled under `test` so host unit tests can exercise KernelWasi with
// mock ops (the allocator/panic handler inside stay kernel-build-only)
#[cfg(any(feature = "kernel", test))]
pub mod kernel;
pub mod jit;
pub mod math;
pub mod validate;
pub mod wasi;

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
