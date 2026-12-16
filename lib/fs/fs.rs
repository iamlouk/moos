//! Generic FS ops: every FS driver in this crate (fat32, fat16, ext2, iso9660)
//! implements this trait over a [`crate::block::BlockDevice`], so the kernel
//! bridge and the FUSE CLI are FS-agnostic. 9p stays C/C++ outside this crate.

use crate::block::BlockDevice;
use crate::Error;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

pub const ATTR_VOLUME_ID: u8 = 0x08;
pub const ATTR_DIRECTORY: u8 = 0x10;
pub const ATTR_ARCHIVE: u8 = 0x20;
pub const ATTR_LFN: u8 = 0x0F;
/// FAT boot-sector signature (offset 510, both FAT16 and FAT32).
pub const BOOT_SIGNATURE: u16 = 0xAA55;

/// Little-endian on-disk scalar access shared by every driver in this crate
/// (FAT and ext2 on-disk structures are little-endian).
pub(crate) fn le_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
pub(crate) fn le_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
pub(crate) fn put_u16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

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

/// An open file handle: the entry identity captured at open time, NOT
/// the path — so reads/writes/stat through the handle keep working after
/// the path was unlinked (unlink-while-open; the resources are freed on
/// the last close, see `close_handle`).
#[derive(Debug, Clone)]
pub struct FileHandle {
    /// entry snapshot at open: attr, first_cluster (FAT) / inode no.
    /// (ext2, carried in the same field), size
    pub entry: DirEntry,
    /// parent dir path + entry name within it (dir-entry updates)
    pub parent: String,
    pub name: String,
    /// full path at open (used to match open handles on unlink)
    pub path: String,
    /// set by unlink-while-open: resources freed on close
    pub deleted: bool,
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

    /// Open `path` (creating it with `attr` when `create`), returning a
    /// handle whose identity survives a later unlink of the path.
    fn open(&mut self, path: &str, create: bool, attr: u8) -> Result<FileHandle, Error>;
    /// Read through a handle (no path re-resolution).
    fn read_handle(&mut self, h: &FileHandle, offset: u64, buf: &mut [u8]) -> Result<usize, Error>;
    /// Write through a handle, updating the handle's entry snapshot.
    fn write_handle(
        &mut self,
        h: &mut FileHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, Error>;
    /// Stat through a handle (no path re-resolution).
    fn stat_handle(&mut self, h: &FileHandle) -> Result<DirEntry, Error>;
    /// Set the size of the file behind a handle: shrinking drops the tail
    /// and frees the blocks/clusters it no longer needs, growing zero-fills.
    /// Updates the handle's entry snapshot; `Error::ReadOnly` on a
    /// read-only FS.
    fn truncate_handle(&mut self, h: &mut FileHandle, size: u64) -> Result<(), Error>;
    /// Close a handle; when it was unlinked while open, its resources
    /// are freed now (deferred delete).
    fn close_handle(&mut self, h: FileHandle) -> Result<(), Error>;
    /// Remove the dir entry of `path` WITHOUT freeing its resources
    /// (used for unlink-while-open; freed by `free_entry` on last close).
    fn mark_deleted(&mut self, path: &str) -> Result<(), Error>;
    /// Free the resources (cluster chain / blocks + inode) of an entry
    /// whose dir entry is already gone.
    fn free_entry(&mut self, entry: &DirEntry) -> Result<(), Error>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsKind {
    Fat32,
    Fat16,
    Ext2,
    Iso9660,
}

/// Byte offset of the ext2 superblock magic within the volume (superblock at
/// byte 1024, s_magic at offset 56 inside it).
pub const EXT2_MAGIC_BYTE_OFFSET: usize = 1024 + 56;
pub const EXT2_SUPER_MAGIC: u16 = 0xEF53;

/// Detect the FS from the first sectors (FAT32: 0x55AA at 510 + "FAT32   ";
/// FAT16: 0x55AA + 16-bit FAT size + cluster count in the FAT16 range;
/// ISO9660: PVD at byte 32768 with type 1 + "CD001"; ext2: magic 0xEF53 at
/// byte offset 1080).
pub fn detect<B: BlockDevice>(dev: &mut B) -> Result<FsKind, Error> {
    let ss = dev.sector_size() as usize;
    let mut s0 = alloc::vec![0u8; ss];
    dev.read_sectors(0, &mut s0)?;
    if ss >= 512 && s0[510] == 0x55 && s0[511] == 0xAA {
        if &s0[82..90] == b"FAT32   " {
            return Ok(FsKind::Fat32);
        }
        // FAT12/16 boot sector: fat_size_16 != 0; the cluster count decides
        // FAT12 (< 4085) vs FAT16 (4085..65525) — we only support FAT16.
        let fat_size_16 = u16::from_le_bytes([s0[22], s0[23]]) as u32;
        let bps = u16::from_le_bytes([s0[11], s0[12]]) as u32;
        let spc = s0[13] as u32;
        let reserved = u16::from_le_bytes([s0[14], s0[15]]) as u32;
        let num_fats = s0[16] as u32;
        let root_entries = u16::from_le_bytes([s0[17], s0[18]]) as u32;
        let total = {
            let t16 = u16::from_le_bytes([s0[19], s0[20]]) as u32;
            if t16 != 0 {
                t16
            } else {
                u32::from_le_bytes([s0[32], s0[33], s0[34], s0[35]])
            }
        };
        if fat_size_16 != 0 && bps != 0 && spc != 0 {
            let root_dir_sectors = (root_entries * 32).div_ceil(bps);
            let data_start = reserved + num_fats * fat_size_16 + root_dir_sectors;
            if total > data_start {
                let clusters = (total - data_start) / spc;
                if (crate::fat16::FAT16_MIN_CLUSTERS..crate::fat32::FAT32_MIN_CLUSTERS)
                    .contains(&clusters)
                {
                    return Ok(FsKind::Fat16);
                }
            }
        }
    }
    // ISO9660: volume descriptors start at byte 32768; the first must be
    // the primary volume descriptor (type 1, "CD001")
    let pvd_off = crate::iso9660::PVD_BYTE_OFFSET;
    if ss != 0 && pvd_off.is_multiple_of(ss) {
        let pvd_lba = (pvd_off / ss) as u64;
        let mut vd = alloc::vec![0u8; ss];
        if pvd_lba < dev.num_sectors()
            && dev.read_sectors(pvd_lba, &mut vd).is_ok()
            && vd[pvd_off - pvd_lba as usize * ss] == 1
            && &vd[pvd_off - pvd_lba as usize * ss + 1..pvd_off - pvd_lba as usize * ss + 6]
                == b"CD001"
        {
            return Ok(FsKind::Iso9660);
        }
    }
    // ext2/3/4 superblock starts at byte 1024
    let sb_sector = (EXT2_MAGIC_BYTE_OFFSET / ss) as u64;
    let mut sb = alloc::vec![0u8; ss];
    dev.read_sectors(sb_sector, &mut sb)?;
    let off = EXT2_MAGIC_BYTE_OFFSET - sb_sector as usize * ss;
    if off + 2 <= ss && u16::from_le_bytes([sb[off], sb[off + 1]]) == EXT2_SUPER_MAGIC {
        return Ok(FsKind::Ext2);
    }
    Err(Error::Unsupported)
}

/// Mount any supported FS, auto-detected from the device.
pub fn mount<B: BlockDevice + 'static>(mut dev: B) -> Result<Box<dyn FileSystem>, Error> {
    match detect(&mut dev)? {
        FsKind::Fat32 => Ok(Box::new(crate::fat32::Fat32::mount(dev)?)),
        FsKind::Fat16 => Ok(Box::new(crate::fat16::Fat16::mount(dev)?)),
        FsKind::Ext2 => Ok(Box::new(crate::ext2::Ext2::mount(dev)?)),
        FsKind::Iso9660 => Ok(Box::new(crate::iso9660::Iso9660::mount(dev)?)),
    }
}
