//! Generic FS ops: every FS driver in this crate (fat32 today, ext2 later)
//! implements this trait over a [`crate::block::BlockDevice`], so the kernel
//! bridge and the FUSE CLI are FS-agnostic. 9p stays C/C++ outside this crate.

use crate::block::BlockDevice;
use crate::Error;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

pub const ATTR_VOLUME_ID: u8 = 0x08;
pub const ATTR_DIRECTORY: u8 = 0x10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub attr: u8,
    pub first_cluster: u32, // fat32; ext2 will carry inode no. in a union-ish field
    pub size: u64,
}

impl DirEntry {
    pub fn is_dir(&self) -> bool {
        self.attr & ATTR_DIRECTORY != 0
    }
}

pub trait FileSystem {
    fn lookup(&mut self, path: &str) -> Result<DirEntry, Error>;
    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, Error>;
    fn read_file(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, Error>;
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize, Error>;
    fn create(&mut self, path: &str, attr: u8) -> Result<DirEntry, Error>;
    fn mkdir(&mut self, path: &str) -> Result<(), Error>;
    fn unlink(&mut self, path: &str) -> Result<(), Error>;
    fn flush(&mut self) -> Result<(), Error>;
}

pub enum FsKind {
    Fat32,
    // Ext2 later: superblock magic 0xEF53 at byte offset 1024
}

/// Detect the FS from the first sectors (FAT32: 0x55AA at 510 + "FAT32   ";
/// ext2: magic 0xEF53 at offset 1080 of the superblock).
pub fn detect<B: BlockDevice>(dev: &mut B) -> Result<FsKind, Error> {
    let ss = dev.sector_size() as usize;
    let mut s0 = alloc::vec![0u8; ss];
    dev.read_sectors(0, &mut s0)?;
    if s0[510] == 0x55 && s0[511] == 0xAA && &s0[82..90] == b"FAT32   " {
        return Ok(FsKind::Fat32);
    }
    // ext2/3/4 superblock starts at byte 1024
    let sb_sector = 1024 / ss as u64;
    let mut sb = alloc::vec![0u8; ss];
    dev.read_sectors(sb_sector, &mut sb)?;
    let magic = u16::from_le_bytes([sb[1080 - sb_sector as usize * ss], sb[1081 - sb_sector as usize * ss]]);
    if magic == 0xEF53 {
        return Err(Error::Unsupported); // detected but no driver yet
    }
    Err(Error::NotFat32)
}

/// Mount any supported FS, auto-detected from the device.
pub fn mount<B: BlockDevice + 'static>(mut dev: B) -> Result<Box<dyn FileSystem>, Error> {
    match detect(&mut dev)? {
        FsKind::Fat32 => Ok(Box::new(crate::fat32::Fat32::mount(dev)?)),
    }
}
