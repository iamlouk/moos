//! FAT32 driver (8.3 names, read+write) — one FS in the generic moos-fs crate.

pub mod bpb;
pub mod fat;
pub mod mkfs;

pub use fat::Fat32;
