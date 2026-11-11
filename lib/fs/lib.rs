#![cfg_attr(not(feature = "std"), no_std)]
//! moos(k) generic file system crate — one nostd+alloc crate for all Rust FS
//! drivers (fat32 today, ext2 later), usable from the kernel (staticlib +
//! ops-table block device bridge, feature `kernel`) and from userspace (host
//! CLI mounting a .img via FUSE). 9p stays C/C++ in kernel/fs/9p, outside.

extern crate alloc;

pub mod block;
pub mod fat32;
pub mod fs;
// also compiled under `test` so host unit tests can exercise the ops-table
// bridge with mock ops (the allocator/panic handler inside stay kernel-only)
#[cfg(any(feature = "kernel", test))]
pub mod kernel;

use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Io,
    BadBootSignature,
    UnsupportedSectorSize,
    NotFat32,
    NotFound,
    NotADirectory,
    IsADirectory,
    NoSpace,
    Unsupported,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Error::Io => "io error",
            Error::BadBootSignature => "bad boot signature",
            Error::UnsupportedSectorSize => "unsupported sector size",
            Error::NotFat32 => "not a FAT32 volume",
            Error::NotFound => "not found",
            Error::NotADirectory => "not a directory",
            Error::IsADirectory => "is a directory",
            Error::NoSpace => "no space left on device",
            Error::Unsupported => "unsupported file system",
        };
        f.write_str(s)
    }
}
