//! ext2 driver (read+write) — one FS in the generic moos-fs crate.
//! Superblock/group-descriptor/inode parse, classic 12 direct + single/
//! double/triple indirect block map, dir entries, bitmap alloc. Extent-based
//! (ext4) inodes are rejected with Error::Unsupported.
//! On-disk layout reference: linux/fs/ext2/{super.c,inode.c,dir.c,namei.c}.

use crate::block::BlockDevice;
use crate::fs::{le_u16, le_u32, put_u16, ATTR_DIRECTORY};
use crate::Error;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub const SUPER_MAGIC: u16 = 0xEF53;
pub const SUPERBLOCK_BYTE_OFFSET: usize = 1024;
const SUPERBLOCK_SIZE: usize = 1024;
const GROUP_DESC_SIZE: usize = 32;
const ROOT_INO: u32 = 2;
const GOOD_OLD_INODE_SIZE: u16 = 128;
const NDIR_BLOCKS: usize = 12;
const N_BLOCKS: usize = 15; // i_block[]: 12 direct + single/double/triple
const IND_SINGLE: usize = 12;
const IND_DOUBLE: usize = 13;
const IND_TRIPLE: usize = 14;

const MODE_TYPE_MASK: u16 = 0xF000;
const MODE_DIR: u16 = 0x4000;
const MODE_REG: u16 = 0x8000;

const FT_UNKNOWN: u8 = 0;
const FT_REG: u8 = 1;
const FT_DIR: u8 = 2;

const REV_DYNAMIC: u32 = 1;
const INCOMPAT_FILETYPE: u32 = 0x0002;
const INCOMPAT_SUPPORTED: u32 = INCOMPAT_FILETYPE;
const EXTENTS_FL: u32 = 0x0008_0000;

const DIR_ENTRY_FIXED: usize = 8; // inode + rec_len + name_len + file_type
const NAME_MAX: usize = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuperBlock {
    pub inodes_count: u32,
    pub blocks_count: u32,
    pub free_blocks: u32,
    pub free_inodes: u32,
    pub first_data_block: u32,
    pub log_block_size: u32,
    pub blocks_per_group: u32,
    pub inodes_per_group: u32,
    pub rev_level: u32,
    pub first_ino: u32,
    pub inode_size: u16,
    pub incompat_features: u32,
}

impl SuperBlock {
    /// Parse the 1024-byte superblock (starting at byte 1024 of the volume).
    pub fn parse(b: &[u8]) -> Result<SuperBlock, Error> {
        if b.len() < SUPERBLOCK_SIZE || le_u16(b, 56) != SUPER_MAGIC {
            return Err(Error::NotExt2);
        }
        let rev_level = le_u32(b, 76);
        let (first_ino, inode_size) = if rev_level >= REV_DYNAMIC {
            (le_u32(b, 84), le_u16(b, 88))
        } else {
            (11, GOOD_OLD_INODE_SIZE)
        };
        let sb = SuperBlock {
            inodes_count: le_u32(b, 0),
            blocks_count: le_u32(b, 4),
            free_blocks: le_u32(b, 12),
            free_inodes: le_u32(b, 16),
            first_data_block: le_u32(b, 20),
            log_block_size: le_u32(b, 24),
            blocks_per_group: le_u32(b, 32),
            inodes_per_group: le_u32(b, 40),
            rev_level,
            first_ino,
            inode_size,
            incompat_features: le_u32(b, 96),
        };
        let block_size = sb.block_size() as u64;
        if sb.log_block_size > 3
            || sb.blocks_per_group == 0
            || sb.inodes_per_group == 0
            || sb.inode_size < GOOD_OLD_INODE_SIZE
            || !sb.inode_size.is_power_of_two()
            || sb.inode_size as u64 > block_size
            // bitmaps are one block: more bits than that can never be addressed
            || sb.blocks_per_group as u64 > 8 * block_size
            || sb.inodes_per_group as u64 > 8 * block_size
            || sb.inodes_count == 0
            || sb.blocks_count <= sb.first_data_block
        {
            return Err(Error::NotExt2);
        }
        if sb.incompat_features & !INCOMPAT_SUPPORTED != 0 {
            return Err(Error::Unsupported); // e.g. compression
        }
        Ok(sb)
    }

    pub fn block_size(&self) -> usize {
        1024 << self.log_block_size
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupDesc {
    pub block_bitmap: u32,
    pub inode_bitmap: u32,
    pub inode_table: u32,
    pub free_blocks: u16,
    pub free_inodes: u16,
    pub used_dirs: u16,
}

impl GroupDesc {
    fn parse(b: &[u8]) -> GroupDesc {
        GroupDesc {
            block_bitmap: le_u32(b, 0),
            inode_bitmap: le_u32(b, 4),
            inode_table: le_u32(b, 8),
            free_blocks: le_u16(b, 12),
            free_inodes: le_u16(b, 14),
            used_dirs: le_u16(b, 16),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inode {
    pub mode: u16,
    pub size: u64,
    pub links: u16,
    pub blocks: u32, // in 512-byte sectors
    pub flags: u32,
    pub block: [u32; N_BLOCKS],
}

impl Inode {
    fn parse(b: &[u8]) -> Result<Inode, Error> {
        let flags = le_u32(b, 32);
        if flags & EXTENTS_FL != 0 {
            return Err(Error::Unsupported); // ext4 extents, not classic block map
        }
        let mut block = [0u32; N_BLOCKS];
        for (i, slot) in block.iter_mut().enumerate() {
            *slot = le_u32(b, 40 + i * 4);
        }
        Ok(Inode {
            mode: le_u16(b, 0),
            size: le_u32(b, 4) as u64 | (le_u32(b, 108) as u64) << 32, // i_dir_acl = size high
            links: le_u16(b, 26),
            blocks: le_u32(b, 28),
            flags,
            block,
        })
    }

    fn serialize(&self, b: &mut [u8]) {
        for v in b.iter_mut() {
            *v = 0;
        }
        b[0..2].copy_from_slice(&self.mode.to_le_bytes());
        b[4..8].copy_from_slice(&(self.size as u32).to_le_bytes());
        b[26..28].copy_from_slice(&self.links.to_le_bytes());
        b[28..32].copy_from_slice(&self.blocks.to_le_bytes());
        b[32..36].copy_from_slice(&self.flags.to_le_bytes());
        for (i, blk) in self.block.iter().enumerate() {
            b[40 + i * 4..44 + i * 4].copy_from_slice(&blk.to_le_bytes());
        }
        b[108..112].copy_from_slice(&((self.size >> 32) as u32).to_le_bytes());
    }

    pub fn is_dir(&self) -> bool {
        self.mode & MODE_TYPE_MASK == MODE_DIR
    }

    fn zeroed() -> Inode {
        Inode {
            mode: 0,
            size: 0,
            links: 0,
            blocks: 0,
            flags: 0,
            block: [0; N_BLOCKS],
        }
    }
}

/// One raw directory entry (inode number + name + file type).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDirEntry {
    pub ino: u32,
    pub file_type: u8,
    pub name: String,
}

pub struct Ext2<B: BlockDevice> {
    dev: B,
    sb: SuperBlock,
    block_size: usize,
    groups: u32,
    gdt_block: u32, // first block holding the group descriptor table
}

impl<B: BlockDevice> Ext2<B> {
    pub fn mount(mut dev: B) -> Result<Self, Error> {
        let ss = dev.sector_size() as usize;
        if !ss.is_power_of_two() || ss > SUPERBLOCK_SIZE {
            return Err(Error::UnsupportedSectorSize);
        }
        let lba0 = (SUPERBLOCK_BYTE_OFFSET / ss) as u64;
        let nsec = (SUPERBLOCK_SIZE / ss).max(1);
        let mut raw = alloc::vec![0u8; nsec * ss];
        dev.read_sectors(lba0, &mut raw)?;
        let sb = SuperBlock::parse(&raw[SUPERBLOCK_BYTE_OFFSET - lba0 as usize * ss..])?;
        let block_size = sb.block_size();
        let dev_bytes = dev.num_sectors().checked_mul(ss as u64).ok_or(Error::Io)?;
        if block_size % ss != 0 || block_size as u64 > dev_bytes {
            return Err(Error::UnsupportedSectorSize);
        }
        let groups = (sb.blocks_count - sb.first_data_block).div_ceil(sb.blocks_per_group);
        // inode numbers must map into an existing group
        if sb.inodes_count.div_ceil(sb.inodes_per_group) > groups {
            return Err(Error::Corrupt);
        }
        let gdt_block = (SUPERBLOCK_BYTE_OFFSET / block_size) as u32 + 1;
        Ok(Ext2 {
            dev,
            sb,
            block_size,
            groups,
            gdt_block,
        })
    }

    pub fn sb(&self) -> &SuperBlock {
        &self.sb
    }

    pub fn into_inner(self) -> B {
        self.dev
    }

    fn read_bytes(&mut self, byte_off: u64, buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        if !byte_off.is_multiple_of(ss) || !buf.len().is_multiple_of(ss as usize) {
            return Err(Error::Io);
        }
        let lba = byte_off / ss;
        let nsec = buf.len() as u64 / ss;
        if lba
            .checked_add(nsec)
            .is_none_or(|e| e > self.dev.num_sectors())
        {
            return Err(Error::Io);
        }
        self.dev.read_sectors(lba, buf)
    }

    fn read_block(&mut self, blk: u32, buf: &mut [u8]) -> Result<(), Error> {
        if buf.len() != self.block_size {
            return Err(Error::Io);
        }
        self.read_bytes(blk as u64 * self.block_size as u64, buf)
    }

    fn write_bytes(&mut self, byte_off: u64, buf: &[u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        if !byte_off.is_multiple_of(ss) || !buf.len().is_multiple_of(ss as usize) {
            return Err(Error::Io);
        }
        let lba = byte_off / ss;
        let nsec = buf.len() as u64 / ss;
        if lba
            .checked_add(nsec)
            .is_none_or(|e| e > self.dev.num_sectors())
        {
            return Err(Error::Io);
        }
        self.dev.write_sectors(lba, buf)
    }

    fn write_block(&mut self, blk: u32, buf: &[u8]) -> Result<(), Error> {
        if buf.len() != self.block_size {
            return Err(Error::Io);
        }
        self.write_bytes(blk as u64 * self.block_size as u64, buf)
    }

    fn zero_block(&mut self, blk: u32) -> Result<(), Error> {
        let z = alloc::vec![0u8; self.block_size];
        self.write_block(blk, &z)
    }

    fn ptrs_per_block(&self) -> u32 {
        (self.block_size / 4) as u32
    }

    fn group_desc(&mut self, g: u32) -> Result<GroupDesc, Error> {
        let per_block = (self.block_size / GROUP_DESC_SIZE) as u32;
        let blk = self.gdt_block + g / per_block;
        let off = ((g % per_block) as usize) * GROUP_DESC_SIZE;
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(blk, &mut buf)?;
        Ok(GroupDesc::parse(&buf[off..off + GROUP_DESC_SIZE]))
    }

    pub fn read_inode(&mut self, ino: u32) -> Result<Inode, Error> {
        if ino == 0 || ino > self.sb.inodes_count {
            return Err(Error::NotFound);
        }
        let g = (ino - 1) / self.sb.inodes_per_group;
        let idx = (ino - 1) % self.sb.inodes_per_group;
        let gd = self.group_desc(g)?;
        let isize = self.sb.inode_size as u64;
        let blk = gd.inode_table + (idx as u64 * isize / self.block_size as u64) as u32;
        let off = ((idx as u64 * isize) % self.block_size as u64) as usize;
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(blk, &mut buf)?;
        Inode::parse(&buf[off..off + self.sb.inode_size as usize])
    }

    pub fn write_inode(&mut self, ino: u32, inode: &Inode) -> Result<(), Error> {
        if ino == 0 || ino > self.sb.inodes_count {
            return Err(Error::NotFound);
        }
        let g = (ino - 1) / self.sb.inodes_per_group;
        let idx = (ino - 1) % self.sb.inodes_per_group;
        let gd = self.group_desc(g)?;
        let isize = self.sb.inode_size as u64;
        let blk = gd.inode_table + (idx as u64 * isize / self.block_size as u64) as u32;
        let off = ((idx as u64 * isize) % self.block_size as u64) as usize;
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(blk, &mut buf)?;
        inode.serialize(&mut buf[off..off + self.sb.inode_size as usize]);
        self.write_block(blk, &buf)
    }

    fn update_group_desc(&mut self, g: u32, f: impl FnOnce(&mut GroupDesc)) -> Result<(), Error> {
        let per_block = (self.block_size / GROUP_DESC_SIZE) as u32;
        let blk = self.gdt_block + g / per_block;
        let off = ((g % per_block) as usize) * GROUP_DESC_SIZE;
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(blk, &mut buf)?;
        let mut gd = GroupDesc::parse(&buf[off..off + GROUP_DESC_SIZE]);
        f(&mut gd);
        let mut raw = [0u8; GROUP_DESC_SIZE];
        raw[0..4].copy_from_slice(&gd.block_bitmap.to_le_bytes());
        raw[4..8].copy_from_slice(&gd.inode_bitmap.to_le_bytes());
        raw[8..12].copy_from_slice(&gd.inode_table.to_le_bytes());
        raw[12..14].copy_from_slice(&gd.free_blocks.to_le_bytes());
        raw[14..16].copy_from_slice(&gd.free_inodes.to_le_bytes());
        raw[16..18].copy_from_slice(&gd.used_dirs.to_le_bytes());
        buf[off..off + GROUP_DESC_SIZE].copy_from_slice(&raw);
        self.write_block(blk, &buf)
    }

    fn bitmap_get(&mut self, blk: u32, bit: u32) -> Result<bool, Error> {
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(blk, &mut buf)?;
        let byte = (bit / 8) as usize;
        if byte >= buf.len() {
            return Err(Error::Corrupt); // bit past the bitmap block
        }
        Ok(buf[byte] & (1 << (bit % 8)) != 0)
    }

    fn bitmap_set(&mut self, blk: u32, bit: u32, val: bool) -> Result<(), Error> {
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(blk, &mut buf)?;
        let byte = (bit / 8) as usize;
        if byte >= buf.len() {
            return Err(Error::Corrupt);
        }
        let mask = 1u8 << (bit % 8);
        if val {
            buf[byte] |= mask;
        } else {
            buf[byte] &= !mask;
        }
        self.write_block(blk, &buf)
    }

    /// First free data block (marked used); Err(NoSpace) when full.
    fn alloc_block(&mut self) -> Result<u32, Error> {
        for g in 0..self.groups {
            let gd = self.group_desc(g)?;
            for bit in 0..self.sb.blocks_per_group {
                // u64 math: first_data_block + g*bpg + bit can exceed u32 on a
                // corrupt superblock
                let blk = self.sb.first_data_block as u64
                    + g as u64 * self.sb.blocks_per_group as u64
                    + bit as u64;
                if blk >= self.sb.blocks_count as u64 {
                    break;
                }
                if !self.bitmap_get(gd.block_bitmap, bit)? {
                    self.bitmap_set(gd.block_bitmap, bit, true)?;
                    self.update_group_desc(g, |d| d.free_blocks = d.free_blocks.saturating_sub(1))?;
                    self.sb.free_blocks = self.sb.free_blocks.saturating_sub(1);
                    return Ok(blk as u32);
                }
            }
        }
        Err(Error::NoSpace)
    }

    fn free_block(&mut self, blk: u32) -> Result<(), Error> {
        if blk < self.sb.first_data_block || blk >= self.sb.blocks_count {
            return Err(Error::Io);
        }
        let rel = blk - self.sb.first_data_block;
        let g = rel / self.sb.blocks_per_group;
        let bit = rel % self.sb.blocks_per_group;
        let gd = self.group_desc(g)?;
        self.bitmap_set(gd.block_bitmap, bit, false)?;
        self.update_group_desc(g, |d| d.free_blocks = d.free_blocks.saturating_add(1))?;
        self.sb.free_blocks = self.sb.free_blocks.saturating_add(1);
        Ok(())
    }

    /// First free inode (marked used); Err(NoSpace) when full.
    fn alloc_inode(&mut self, is_dir: bool) -> Result<u32, Error> {
        for g in 0..self.groups {
            let gd = self.group_desc(g)?;
            for bit in 0..self.sb.inodes_per_group {
                let ino = g as u64 * self.sb.inodes_per_group as u64 + bit as u64 + 1;
                if ino > self.sb.inodes_count as u64 || ino < self.sb.first_ino as u64 {
                    continue;
                }
                let ino = ino as u32;
                if !self.bitmap_get(gd.inode_bitmap, bit)? {
                    self.bitmap_set(gd.inode_bitmap, bit, true)?;
                    self.update_group_desc(g, |d| {
                        d.free_inodes = d.free_inodes.saturating_sub(1);
                        if is_dir {
                            d.used_dirs = d.used_dirs.saturating_add(1);
                        }
                    })?;
                    self.sb.free_inodes = self.sb.free_inodes.saturating_sub(1);
                    return Ok(ino);
                }
            }
        }
        Err(Error::NoSpace)
    }

    fn free_inode(&mut self, ino: u32, is_dir: bool) -> Result<(), Error> {
        // Zero the inode: fsck treats a non-zero inode with a clear bitmap bit
        // as a deleted-but-dirty inode.
        self.write_inode(ino, &Inode::zeroed())?;
        let g = (ino - 1) / self.sb.inodes_per_group;
        let bit = (ino - 1) % self.sb.inodes_per_group;
        let gd = self.group_desc(g)?;
        self.bitmap_set(gd.inode_bitmap, bit, false)?;
        self.update_group_desc(g, |d| {
            d.free_inodes = d.free_inodes.saturating_add(1);
            if is_dir {
                d.used_dirs = d.used_dirs.saturating_sub(1);
            }
        })?;
        self.sb.free_inodes = self.sb.free_inodes.saturating_add(1);
        Ok(())
    }

    /// Resolve `idx` inside the indirect block `ptr` (`level` 1 = data ptrs).
    /// Returns the physical block, 0 for a hole.
    fn ind_block_of(&mut self, ptr: u32, level: u32, idx: u32) -> Result<u32, Error> {
        if ptr == 0 {
            return Ok(0);
        }
        let ppb = self.ptrs_per_block();
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(ptr, &mut buf)?;
        let child = le_u32(&buf, (idx % ppb) as usize * 4);
        if level == 1 {
            return Ok(child);
        }
        self.ind_block_of(child, level - 1, idx / ppb)
    }

    /// Physical data block for `logical` in `inode`, 0 = hole/sparse.
    fn block_of(&mut self, inode: &Inode, logical: u32) -> Result<u32, Error> {
        let ppb = self.ptrs_per_block();
        let base = NDIR_BLOCKS as u32;
        if logical < base {
            Ok(inode.block[logical as usize])
        } else if logical < base + ppb {
            self.ind_block_of(inode.block[IND_SINGLE], 1, logical - base)
        } else if logical < base + ppb + ppb * ppb {
            self.ind_block_of(inode.block[IND_DOUBLE], 2, logical - base - ppb)
        } else if logical < base + ppb + ppb * ppb + ppb * ppb * ppb {
            self.ind_block_of(inode.block[IND_TRIPLE], 3, logical - base - ppb - ppb * ppb)
        } else {
            Err(Error::NoSpace) // beyond the classic triple-indirect limit
        }
    }

    /// Like [`Self::block_of`] but allocates missing data/indirect blocks.
    fn block_of_mut(&mut self, inode: &mut Inode, logical: u32) -> Result<u32, Error> {
        let ppb = self.ptrs_per_block();
        let base = NDIR_BLOCKS as u32;
        if logical < base {
            let slot = logical as usize;
            if inode.block[slot] == 0 {
                inode.block[slot] = self.alloc_block()?;
                self.zero_block(inode.block[slot])?;
            }
            return Ok(inode.block[slot]);
        }
        let (ptr_idx, level, idx) = if logical < base + ppb {
            (IND_SINGLE, 1u32, logical - base)
        } else if logical < base + ppb + ppb * ppb {
            (IND_DOUBLE, 2, logical - base - ppb)
        } else if logical < base + ppb + ppb * ppb + ppb * ppb * ppb {
            (IND_TRIPLE, 3, logical - base - ppb - ppb * ppb)
        } else {
            return Err(Error::NoSpace);
        };
        if inode.block[ptr_idx] == 0 {
            inode.block[ptr_idx] = self.alloc_block()?;
            self.zero_block(inode.block[ptr_idx])?;
        }
        let root = inode.block[ptr_idx];
        self.ind_block_of_mut(root, level, idx)
    }

    fn ind_block_of_mut(&mut self, ptr: u32, level: u32, idx: u32) -> Result<u32, Error> {
        let ppb = self.ptrs_per_block();
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(ptr, &mut buf)?;
        let slot = (idx % ppb) as usize * 4;
        let mut child = le_u32(&buf, slot);
        if child == 0 {
            child = self.alloc_block()?;
            self.zero_block(child)?;
            buf[slot..slot + 4].copy_from_slice(&child.to_le_bytes());
            self.write_block(ptr, &buf)?;
        }
        if level == 1 {
            return Ok(child);
        }
        self.ind_block_of_mut(child, level - 1, idx / ppb)
    }

    fn sectors_per_block(&self) -> u32 {
        (self.block_size / 512) as u32
    }

    /// 512-byte sectors used by everything under indirect block `ptr`.
    fn count_indirect(&mut self, ptr: u32, level: u32) -> Result<u32, Error> {
        if ptr == 0 {
            return Ok(0);
        }
        let spb = self.sectors_per_block();
        let ppb = self.ptrs_per_block();
        let mut n = spb; // the indirect block itself
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(ptr, &mut buf)?;
        for i in 0..ppb {
            let child = le_u32(&buf, i as usize * 4);
            if child == 0 {
                continue;
            }
            if level == 1 {
                n += spb;
            } else {
                n += self.count_indirect(child, level - 1)?;
            }
        }
        Ok(n)
    }

    fn count_blocks(&mut self, inode: &Inode) -> Result<u32, Error> {
        let spb = self.sectors_per_block();
        let mut n = 0u32;
        for i in 0..NDIR_BLOCKS {
            if inode.block[i] != 0 {
                n += spb;
            }
        }
        n += self.count_indirect(inode.block[IND_SINGLE], 1)?;
        n += self.count_indirect(inode.block[IND_DOUBLE], 2)?;
        n += self.count_indirect(inode.block[IND_TRIPLE], 3)?;
        Ok(n)
    }

    fn free_indirect(&mut self, ptr: u32, level: u32) -> Result<(), Error> {
        if ptr == 0 {
            return Ok(());
        }
        let ppb = self.ptrs_per_block();
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(ptr, &mut buf)?;
        for i in 0..ppb {
            let child = le_u32(&buf, i as usize * 4);
            if child == 0 {
                continue;
            }
            if level == 1 {
                self.free_block(child)?;
            } else {
                self.free_indirect(child, level - 1)?;
            }
        }
        self.free_block(ptr)
    }

    /// Free the data blocks past the first `keep_data` inside indirect block
    /// `ptr` and, recursively, the blocks that become empty; true when `ptr`
    /// itself is empty afterwards (the caller frees it).
    fn trim_indirect(&mut self, ptr: u32, level: u32, keep_data: u32) -> Result<bool, Error> {
        let ppb = self.ptrs_per_block();
        let mut buf = alloc::vec![0u8; self.block_size];
        self.read_block(ptr, &mut buf)?;
        let mut empty = true;
        let mut changed = false;
        for i in 0..ppb {
            let slot = i as usize * 4;
            let child = le_u32(&buf, slot);
            if child == 0 {
                continue;
            }
            if level == 1 {
                if i < keep_data {
                    empty = false;
                    continue;
                }
                self.free_block(child)?;
            } else {
                let cap = ppb.pow(level - 1); // data blocks per child subtree
                let keep = keep_data.saturating_sub(i * cap);
                if !self.trim_indirect(child, level - 1, keep)? {
                    empty = false;
                    continue;
                }
                self.free_block(child)?;
            }
            buf[slot..slot + 4].fill(0);
            changed = true;
        }
        if changed {
            self.write_block(ptr, &buf)?;
        }
        Ok(empty)
    }

    /// Free every block of `inode` past the first `keep` data blocks,
    /// including the indirect blocks that become empty.
    fn truncate_blocks(&mut self, inode: &mut Inode, keep: u32) -> Result<(), Error> {
        for i in (keep.min(NDIR_BLOCKS as u32) as usize)..NDIR_BLOCKS {
            if inode.block[i] != 0 {
                self.free_block(inode.block[i])?;
                inode.block[i] = 0;
            }
        }
        let ppb = self.ptrs_per_block();
        let mut off = NDIR_BLOCKS as u32;
        for (slot, level) in [(IND_SINGLE, 1u32), (IND_DOUBLE, 2u32), (IND_TRIPLE, 3u32)] {
            let ptr = inode.block[slot];
            if ptr != 0 && self.trim_indirect(ptr, level, keep.saturating_sub(off))? {
                self.free_block(ptr)?;
                inode.block[slot] = 0;
            }
            off += ppb.pow(level);
        }
        Ok(())
    }

    /// Zero `[from, to)` of `inode`, allocating the blocks the range covers.
    fn zero_inode_range(&mut self, inode: &mut Inode, from: u64, to: u64) -> Result<(), Error> {
        let bs = self.block_size;
        let mut pos = from;
        while pos < to {
            let logical = (pos / bs as u64) as u32;
            let start = (pos % bs as u64) as usize;
            let n = (bs - start).min((to - pos) as usize);
            let phys = self.block_of_mut(inode, logical)?;
            let mut b = alloc::vec![0u8; bs];
            self.read_block(phys, &mut b)?;
            b[start..start + n].fill(0);
            self.write_block(phys, &b)?;
            pos += n as u64;
        }
        Ok(())
    }

    /// Free all data + indirect blocks of `inode`.
    fn free_inode_blocks(&mut self, inode: &Inode) -> Result<(), Error> {
        for i in 0..NDIR_BLOCKS {
            if inode.block[i] != 0 {
                self.free_block(inode.block[i])?;
            }
        }
        self.free_indirect(inode.block[IND_SINGLE], 1)?;
        self.free_indirect(inode.block[IND_DOUBLE], 2)?;
        self.free_indirect(inode.block[IND_TRIPLE], 3)?;
        Ok(())
    }

    /// Read up to `buf.len()` bytes of inode `ino` at `offset`; returns count.
    pub fn read_inode_data(
        &mut self,
        ino: u32,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        let inode = self.read_inode(ino)?;
        if inode.is_dir() {
            return Err(Error::IsADirectory);
        }
        if offset >= inode.size {
            return Ok(0);
        }
        let bs = self.block_size;
        // block indexes are u32; refuse to truncate a huge offset into one
        if offset / bs as u64 > u32::MAX as u64 {
            return Err(Error::NoSpace);
        }
        let want = (inode.size - offset).min(buf.len() as u64) as usize;
        let mut done = 0usize;
        let mut pos = offset;
        let mut logical = (offset / bs as u64) as u32;
        while done < want {
            let in_blk = (pos % bs as u64) as usize;
            let n = (bs - in_blk).min(want - done);
            let phys = self.block_of(&inode, logical)?;
            if phys == 0 {
                buf[done..done + n].fill(0); // hole
            } else {
                let mut b = alloc::vec![0u8; bs];
                self.read_block(phys, &mut b)?;
                buf[done..done + n].copy_from_slice(&b[in_blk..in_blk + n]);
            }
            done += n;
            pos += n as u64;
            logical += 1;
        }
        Ok(done)
    }

    /// Live entries of directory inode `ino` ("." / ".." skipped).
    pub fn read_dir_raw(&mut self, ino: u32) -> Result<Vec<RawDirEntry>, Error> {
        let inode = self.read_inode(ino)?;
        if !inode.is_dir() {
            return Err(Error::NotADirectory);
        }
        let bs = self.block_size;
        let nblocks = (inode.size as usize).div_ceil(bs) as u32;
        let mut out = Vec::new();
        for logical in 0..nblocks {
            let phys = self.block_of(&inode, logical)?;
            if phys == 0 {
                continue;
            }
            let mut b = alloc::vec![0u8; bs];
            self.read_block(phys, &mut b)?;
            let mut off = 0usize;
            while off + DIR_ENTRY_FIXED <= bs {
                let rec_len = le_u16(&b, off + 4) as usize;
                if rec_len < DIR_ENTRY_FIXED || off + rec_len > bs {
                    return Err(Error::Io); // corrupt entry
                }
                let dino = le_u32(&b, off);
                let name_len = b[off + 6] as usize;
                if dino != 0 && name_len > 0 && off + DIR_ENTRY_FIXED + name_len <= off + rec_len {
                    let name =
                        String::from_utf8_lossy(&b[off + 8..off + 8 + name_len]).into_owned();
                    if name != "." && name != ".." {
                        out.push(RawDirEntry {
                            ino: dino,
                            file_type: b[off + 7],
                            name,
                        });
                    }
                }
                off += rec_len;
            }
        }
        Ok(out)
    }

    /// Inode number for `path` ("/" = root, components case-sensitive).
    pub fn lookup_ino(&mut self, path: &str) -> Result<u32, Error> {
        let mut ino = ROOT_INO;
        for comp in path.split('/').filter(|s| !s.is_empty()) {
            let entry = self
                .read_dir_raw(ino)?
                .into_iter()
                .find(|e| e.name == comp)
                .ok_or(Error::NotFound)?;
            ino = entry.ino;
        }
        Ok(ino)
    }

    fn entry_of(&mut self, ino: u32, name: &str) -> Result<crate::fs::DirEntry, Error> {
        let inode = self.read_inode(ino)?;
        Ok(crate::fs::DirEntry {
            name: name.to_string(),
            attr: if inode.is_dir() { ATTR_DIRECTORY } else { 0 },
            first_cluster: ino, // ext2: inode number in the fat32-shaped field
            size: inode.size,
        })
    }

    /// Insert `name` -> `ino` into directory `pino` (splitting a free entry or
    /// growing the directory by one block).
    fn dir_add(&mut self, pino: u32, ino: u32, name: &str, ftype: u8) -> Result<(), Error> {
        if name.is_empty() || name.len() > NAME_MAX || name.contains('/') {
            return Err(Error::Unsupported);
        }
        let need = (DIR_ENTRY_FIXED + name.len() + 3) & !3;
        let mut pinode = self.read_inode(pino)?;
        if !pinode.is_dir() {
            return Err(Error::NotADirectory);
        }
        let bs = self.block_size;
        let nblocks = (pinode.size as usize).div_ceil(bs) as u32;
        for logical in 0..nblocks {
            let phys = self.block_of(&pinode, logical)?;
            if phys == 0 {
                continue;
            }
            let mut b = alloc::vec![0u8; bs];
            self.read_block(phys, &mut b)?;
            let mut off = 0usize;
            while off + DIR_ENTRY_FIXED <= bs {
                let rec_len = le_u16(&b, off + 4) as usize;
                if rec_len < DIR_ENTRY_FIXED || off + rec_len > bs {
                    return Err(Error::Io);
                }
                let dino = le_u32(&b, off);
                let name_len = b[off + 6] as usize;
                let actual = (DIR_ENTRY_FIXED + name_len + 3) & !3;
                let placed = if dino == 0 && rec_len >= need {
                    // reuse a free entry; the leftover only becomes a free tail
                    // when it can hold a whole entry — a 4-byte stub is corrupt
                    let kept = if rec_len - need >= DIR_ENTRY_FIXED {
                        need
                    } else {
                        rec_len
                    };
                    put_dir_entry(&mut b, off, ino, kept as u16, ftype, name);
                    if rec_len > kept {
                        put_dir_entry(
                            &mut b,
                            off + kept,
                            0,
                            (rec_len - kept) as u16,
                            FT_UNKNOWN,
                            "",
                        );
                    }
                    true
                } else if rec_len >= actual + need {
                    // split: shrink this entry to its actual size, insert after
                    put_u16(&mut b, off + 4, actual as u16);
                    put_dir_entry(
                        &mut b,
                        off + actual,
                        ino,
                        (rec_len - actual) as u16,
                        ftype,
                        name,
                    );
                    true
                } else {
                    false
                };
                if placed {
                    self.write_block(phys, &b)?;
                    return Ok(());
                }
                off += rec_len;
            }
        }
        // no room anywhere: grow the directory by one block
        let phys = self.block_of_mut(&mut pinode, nblocks)?;
        pinode.size += bs as u64;
        pinode.blocks = self.count_blocks(&pinode)?;
        self.write_inode(pino, &pinode)?;
        let mut b = alloc::vec![0u8; bs];
        put_dir_entry(&mut b, 0, ino, need as u16, ftype, name);
        put_dir_entry(&mut b, need, 0, (bs - need) as u16, FT_UNKNOWN, "");
        self.write_block(phys, &b)
    }

    /// Remove `name` from directory `pino` (entry marked inode=0); returns the
    /// removed inode number.
    fn dir_remove(&mut self, pino: u32, name: &str) -> Result<u32, Error> {
        let pinode = self.read_inode(pino)?;
        if !pinode.is_dir() {
            return Err(Error::NotADirectory);
        }
        let bs = self.block_size;
        let nblocks = (pinode.size as usize).div_ceil(bs) as u32;
        for logical in 0..nblocks {
            let phys = self.block_of(&pinode, logical)?;
            if phys == 0 {
                continue;
            }
            let mut b = alloc::vec![0u8; bs];
            self.read_block(phys, &mut b)?;
            let mut off = 0usize;
            while off + DIR_ENTRY_FIXED <= bs {
                let rec_len = le_u16(&b, off + 4) as usize;
                if rec_len < DIR_ENTRY_FIXED || off + rec_len > bs {
                    return Err(Error::Io);
                }
                let dino = le_u32(&b, off);
                let name_len = b[off + 6] as usize;
                if dino != 0 && off + DIR_ENTRY_FIXED + name_len <= off + rec_len {
                    let ename = String::from_utf8_lossy(&b[off + 8..off + 8 + name_len]);
                    if ename == name {
                        b[off..off + 4].copy_from_slice(&0u32.to_le_bytes());
                        self.write_block(phys, &b)?;
                        return Ok(dino);
                    }
                }
                off += rec_len;
            }
        }
        Err(Error::NotFound)
    }

    /// Create a file/dir entry; returns the inode (existing one if present).
    pub fn create(&mut self, path: &str, attr: u8) -> Result<u32, Error> {
        if let Ok(ino) = self.lookup_ino(path) {
            return Ok(ino);
        }
        let (parent, name) = split_parent(path);
        let pino = self.lookup_ino(&parent)?;
        let pinode = self.read_inode(pino)?;
        if !pinode.is_dir() {
            return Err(Error::NotADirectory);
        }
        let is_dir = attr & ATTR_DIRECTORY != 0;
        let ino = self.alloc_inode(is_dir)?;
        let inode = Inode {
            mode: if is_dir {
                MODE_DIR | 0o755
            } else {
                MODE_REG | 0o644
            },
            size: 0,
            links: if is_dir { 2 } else { 1 },
            blocks: 0,
            flags: 0,
            block: [0; N_BLOCKS],
        };
        self.write_inode(ino, &inode)?;
        self.dir_add(pino, ino, &name, if is_dir { FT_DIR } else { FT_REG })?;
        Ok(ino)
    }

    /// Write `data` at `offset` in the file at `path`, allocating blocks.
    pub fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let ino = self.lookup_ino(path)?;
        let (done, _) = self.write_ino(ino, offset, data)?;
        Ok(done)
    }

    /// Write by inode number (handle-based writes: no path re-resolution;
    /// works after the path was unlinked while the inode is kept alive).
    /// Returns (bytes written, new size).
    pub fn write_ino(&mut self, ino: u32, offset: u64, data: &[u8]) -> Result<(usize, u64), Error> {
        let mut inode = self.read_inode(ino)?;
        if inode.is_dir() {
            return Err(Error::IsADirectory);
        }
        let bs = self.block_size;
        let end = offset
            .checked_add(data.len() as u64)
            .ok_or(Error::NoSpace)?;
        if offset > inode.size && inode.size % bs as u64 != 0 {
            // a write past EOF must not expose the old bytes of that block
            let old = inode.size;
            let end = ((old / bs as u64 + 1) * bs as u64).min(offset);
            self.zero_inode_range(&mut inode, old, end)?;
        }
        let mut pos = offset;
        let mut done = 0usize;
        while done < data.len() {
            if pos / bs as u64 > u32::MAX as u64 {
                return Err(Error::NoSpace); // block index would truncate
            }
            let logical = (pos / bs as u64) as u32;
            let in_blk = (pos % bs as u64) as usize;
            let n = (bs - in_blk).min(data.len() - done);
            let phys = self.block_of_mut(&mut inode, logical)?;
            let mut b = alloc::vec![0u8; bs];
            self.read_block(phys, &mut b)?;
            b[in_blk..in_blk + n].copy_from_slice(&data[done..done + n]);
            self.write_block(phys, &b)?;
            done += n;
            pos += n as u64;
        }
        if end > inode.size {
            inode.size = end;
        }
        inode.blocks = self.count_blocks(&inode)?;
        self.write_inode(ino, &inode)?;
        Ok((done, inode.size))
    }

    /// Set the size of inode `ino`: shrink frees the blocks past the new end,
    /// grow zero-fills the tail of the block that already held data (blocks
    /// past it stay holes, which read as zeros). Returns the new size.
    pub fn truncate_ino(&mut self, ino: u32, size: u64) -> Result<u64, Error> {
        let mut inode = self.read_inode(ino)?;
        if inode.is_dir() {
            return Err(Error::IsADirectory);
        }
        if size == inode.size {
            return Ok(size);
        }
        let bs = self.block_size as u64;
        if size < inode.size {
            self.truncate_blocks(&mut inode, size.div_ceil(bs) as u32)?;
        } else if inode.size % bs != 0 {
            // the partial last block keeps its old bytes past the new EOF
            let old = inode.size;
            let end = ((old / bs + 1) * bs).min(size);
            self.zero_inode_range(&mut inode, old, end)?;
        }
        inode.size = size;
        inode.blocks = self.count_blocks(&inode)?;
        self.write_inode(ino, &inode)?;
        Ok(size)
    }

    /// Create a directory with "." and ".." entries.
    pub fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        if self.lookup_ino(path).is_ok() {
            return Ok(());
        }
        let (parent, name) = split_parent(path);
        let pino = self.lookup_ino(&parent)?;
        let mut pinode = self.read_inode(pino)?;
        if !pinode.is_dir() {
            return Err(Error::NotADirectory);
        }
        let ino = self.alloc_inode(true)?;
        let bs = self.block_size;
        let blk = self.alloc_block()?;
        self.zero_block(blk)?;
        let mut inode = Inode {
            mode: MODE_DIR | 0o755,
            size: bs as u64,
            links: 2,
            blocks: self.sectors_per_block(),
            flags: 0,
            block: [0; N_BLOCKS],
        };
        inode.block[0] = blk;
        self.write_inode(ino, &inode)?;
        let mut b = alloc::vec![0u8; bs];
        put_dir_entry(&mut b, 0, ino, 12, FT_DIR, ".");
        put_dir_entry(&mut b, 12, pino, 12, FT_DIR, "..");
        put_dir_entry(&mut b, 24, 0, (bs - 24) as u16, FT_UNKNOWN, "");
        self.write_block(blk, &b)?;
        self.dir_add(pino, ino, &name, FT_DIR)?;
        pinode.links += 1;
        self.write_inode(pino, &pinode)?;
        Ok(())
    }

    /// Delete a file (or empty dir): remove the entry, free blocks + inode.
    pub fn unlink(&mut self, path: &str) -> Result<(), Error> {
        let ino = self.lookup_ino(path)?;
        let (_, name) = split_parent(path);
        let entry = self.entry_of(ino, &name)?;
        self.mark_deleted(path)?;
        self.free_entry(&entry)
    }

    /// Remove the dir entry of `path` WITHOUT freeing the inode/blocks
    /// (unlink-while-open: freed by `free_entry` on the last close).
    pub fn mark_deleted(&mut self, path: &str) -> Result<(), Error> {
        let ino = self.lookup_ino(path)?;
        if ino == ROOT_INO {
            return Err(Error::Io);
        }
        let (parent, name) = split_parent(path);
        let pino = self.lookup_ino(&parent)?;
        let inode = self.read_inode(ino)?;
        let is_dir = inode.is_dir();
        if is_dir && !self.read_dir_raw(ino)?.is_empty() {
            return Err(Error::Io); // directory not empty
        }
        self.dir_remove(pino, &name)?;
        if is_dir {
            let mut pinode = self.read_inode(pino)?;
            pinode.links = pinode.links.saturating_sub(1);
            self.write_inode(pino, &pinode)?;
        }
        Ok(())
    }

    /// Free the blocks + inode of an entry whose dir entry is already gone.
    pub fn free_entry(&mut self, entry: &crate::fs::DirEntry) -> Result<(), Error> {
        let ino = entry.first_cluster; // ext2: inode number
        let inode = self.read_inode(ino)?;
        self.free_inode_blocks(&inode)?;
        self.free_inode(ino, entry.is_dir())
    }

    /// Write the superblock free counts back and flush the device.
    pub fn flush(&mut self) -> Result<(), Error> {
        let ss = self.dev.sector_size() as usize;
        let lba0 = (SUPERBLOCK_BYTE_OFFSET / ss) as u64;
        let nsec = (SUPERBLOCK_SIZE / ss).max(1);
        let mut raw = alloc::vec![0u8; nsec * ss];
        self.dev.read_sectors(lba0, &mut raw)?;
        let off = SUPERBLOCK_BYTE_OFFSET - lba0 as usize * ss;
        raw[off + 12..off + 16].copy_from_slice(&self.sb.free_blocks.to_le_bytes());
        raw[off + 16..off + 20].copy_from_slice(&self.sb.free_inodes.to_le_bytes());
        self.dev.write_sectors(lba0, &raw)?;
        self.dev.flush()
    }
}

fn put_dir_entry(buf: &mut [u8], off: usize, ino: u32, rec_len: u16, ftype: u8, name: &str) {
    buf[off..off + 4].copy_from_slice(&ino.to_le_bytes());
    buf[off + 4..off + 6].copy_from_slice(&rec_len.to_le_bytes());
    buf[off + 6] = name.len() as u8;
    buf[off + 7] = ftype;
    buf[off + 8..off + 8 + name.len()].copy_from_slice(name.as_bytes());
}

/// Split "/a/b/c" into (parent path, name).
fn split_parent(path: &str) -> (String, String) {
    let trimmed = path.trim_matches('/');
    let (parent, name) = match trimmed.rfind('/') {
        Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
        None => ("", trimmed),
    };
    let parent = if parent.is_empty() {
        "/".to_string()
    } else {
        format!("/{parent}")
    };
    (parent, name.to_string())
}

impl<B: BlockDevice> crate::fs::FileSystem for Ext2<B> {
    fn lookup(&mut self, path: &str) -> Result<crate::fs::DirEntry, Error> {
        let ino = self.lookup_ino(path)?;
        let name = path.trim_matches('/').rsplit('/').next().unwrap_or("");
        let name = if name.is_empty() { "/" } else { name };
        self.entry_of(ino, name)
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<crate::fs::DirEntry>, Error> {
        let ino = self.lookup_ino(path)?;
        let raw = self.read_dir_raw(ino)?;
        let mut out = Vec::with_capacity(raw.len());
        for e in raw {
            out.push(self.entry_of(e.ino, &e.name)?);
        }
        Ok(out)
    }
    fn read_file(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let ino = self.lookup_ino(path)?;
        self.read_inode_data(ino, offset, buf)
    }
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize, Error> {
        self.write_at(path, offset, data)
    }
    fn create(&mut self, path: &str, attr: u8) -> Result<crate::fs::DirEntry, Error> {
        let ino = self.create(path, attr)?;
        let (_, name) = split_parent(path);
        self.entry_of(ino, &name)
    }
    fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        self.mkdir(path)
    }
    fn unlink(&mut self, path: &str) -> Result<(), Error> {
        self.unlink(path)
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.flush()
    }
    fn open(&mut self, path: &str, create: bool, attr: u8) -> Result<crate::fs::FileHandle, Error> {
        let ino = if create {
            self.create(path, attr)?
        } else {
            self.lookup_ino(path)?
        };
        let (_, name) = split_parent(path);
        let entry = self.entry_of(ino, &name)?;
        let (parent, _) = split_parent(path);
        Ok(crate::fs::FileHandle {
            entry,
            parent,
            name,
            path: path.to_string(),
            deleted: false,
        })
    }
    fn read_handle(
        &mut self,
        h: &crate::fs::FileHandle,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        self.read_inode_data(h.entry.first_cluster, offset, buf) // first_cluster = ino
    }
    fn write_handle(
        &mut self,
        h: &mut crate::fs::FileHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, Error> {
        let (done, size) = self.write_ino(h.entry.first_cluster, offset, data)?;
        h.entry.size = size;
        Ok(done)
    }
    fn stat_handle(&mut self, h: &crate::fs::FileHandle) -> Result<crate::fs::DirEntry, Error> {
        // the inode is kept alive while the handle is open (deferred
        // delete), so stat through the handle never re-resolves the path
        self.entry_of(h.entry.first_cluster, &h.name)
    }
    fn truncate_handle(&mut self, h: &mut crate::fs::FileHandle, size: u64) -> Result<(), Error> {
        let ino = h.entry.first_cluster; // ext2: inode number
        h.entry.size = self.truncate_ino(ino, size)?;
        Ok(())
    }
    fn close_handle(&mut self, h: crate::fs::FileHandle) -> Result<(), Error> {
        if h.deleted {
            self.free_entry(&h.entry)?; // deferred delete
        }
        Ok(())
    }
    fn mark_deleted(&mut self, path: &str) -> Result<(), Error> {
        self.mark_deleted(path)
    }
    fn free_entry(&mut self, entry: &crate::fs::DirEntry) -> Result<(), Error> {
        self.free_entry(entry)
    }
}

// Minimal hand-built ext2 image: 1 KiB blocks, one group (also used by the
// host CLI's hidden mkfs-ext2 fixture helper and the unit tests below).
const BS: usize = 1024;
const BLOCKS: u32 = 4096; // 4 MiB
const INODES: u32 = 32;
const INODE_TABLE_BLOCK: u32 = 5;
const INODE_TABLE_BLOCKS: u32 = 4; // 32 inodes * 128 B / 1 KiB
const ROOT_DATA_BLOCK: u32 = INODE_TABLE_BLOCK + INODE_TABLE_BLOCKS; // 9
const USED_BLOCKS: u32 = ROOT_DATA_BLOCK + 1; // blocks 0..=9
const SB_OFF: usize = 1024;
const GDT_OFF: usize = 2 * BS;
const FIRST_DATA_BLOCK: u32 = 1; // 1 KiB blocks: block 0 is the boot block
const FIRST_INO: u32 = 11; // inodes 1..=10 reserved
const BLOCK_BITMAP_BLK: u32 = 3;
const INODE_BITMAP_BLK: u32 = 4;
const ROOT_INO_OFF: usize = INODE_TABLE_BLOCK as usize * BS + 128; // inode 2

fn put16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn mkfs_image() -> Vec<u8> {
    let mut img = alloc::vec![0u8; BLOCKS as usize * BS];
    // superblock
    let sb = &mut img[SB_OFF..SB_OFF + 1024];
    put32(sb, 0, INODES); // s_inodes_count
    put32(sb, 4, BLOCKS); // s_blocks_count
    put32(sb, 12, BLOCKS - USED_BLOCKS); // s_free_blocks_count
    put32(sb, 16, INODES - 10); // s_free_inodes_count (1..=10 reserved)
    put32(sb, 20, FIRST_DATA_BLOCK); // s_first_data_block
    put32(sb, 24, 0); // s_log_block_size -> 1024
    put32(sb, 32, 8192); // s_blocks_per_group
    put32(sb, 36, 8192); // s_frags_per_group
    put32(sb, 40, INODES); // s_inodes_per_group
    put16(sb, 56, SUPER_MAGIC);
    put16(sb, 58, 1); // s_state = clean
    put32(sb, 76, REV_DYNAMIC);
    put32(sb, 84, FIRST_INO); // s_first_ino
    put16(sb, 88, GOOD_OLD_INODE_SIZE);
    put32(sb, 96, INCOMPAT_FILETYPE);
    // group descriptor 0
    let gdt = &mut img[GDT_OFF..GDT_OFF + GROUP_DESC_SIZE];
    put32(gdt, 0, BLOCK_BITMAP_BLK);
    put32(gdt, 4, INODE_BITMAP_BLK);
    put32(gdt, 8, INODE_TABLE_BLOCK);
    put16(gdt, 12, (BLOCKS - USED_BLOCKS) as u16);
    put16(gdt, 14, (INODES - 10) as u16);
    put16(gdt, 16, 1); // used_dirs
                       // Bitmaps are relative to s_first_data_block=1: bit i = block/inode i+1.
                       // Start all-set (that marks the padding bits past the fs size), then clear
                       // the free blocks (10..=4095) / inodes (11..=32).
    let bb = BLOCK_BITMAP_BLK as usize * BS;
    img[bb..bb + BS].fill(0xFF);
    for blk in USED_BLOCKS..BLOCKS {
        let bit = blk - FIRST_DATA_BLOCK;
        img[bb + bit as usize / 8] &= !(1u8 << (bit % 8));
    }
    let ib = INODE_BITMAP_BLK as usize * BS;
    img[ib..ib + BS].fill(0xFF);
    for ino in FIRST_INO..=INODES {
        let bit = ino - 1;
        img[ib + bit as usize / 8] &= !(1u8 << (bit % 8));
    }
    // root inode (2): dir, 1 block, links=2
    let ino = &mut img[ROOT_INO_OFF..ROOT_INO_OFF + 128];
    put16(ino, 0, MODE_DIR | 0o755);
    put32(ino, 4, BS as u32); // i_size
    put16(ino, 26, 2); // i_links_count
    put32(ino, 28, 2); // i_blocks (1 KiB = 2 * 512 B)
    put32(ino, 40, ROOT_DATA_BLOCK); // i_block[0]
                                     // root dir block: ".", "..", free tail
    let dir = &mut img[ROOT_DATA_BLOCK as usize * BS..(ROOT_DATA_BLOCK as usize + 1) * BS];
    put32(dir, 0, ROOT_INO);
    put16(dir, 4, 12);
    dir[6] = 1;
    dir[7] = FT_DIR;
    dir[8] = b'.';
    put32(dir, 12, ROOT_INO);
    put16(dir, 16, 12);
    dir[18] = 2;
    dir[19] = FT_DIR;
    dir[20] = b'.';
    dir[21] = b'.';
    put16(dir, 28, (BS - 24) as u16); // free entry to end of block
    img
}

/// Format `dev` as an empty ext2 volume (the minimal test image layout).
pub fn mkfs<B: BlockDevice>(dev: &mut B) -> Result<(), Error> {
    if dev.sector_size() != 512 {
        return Err(Error::UnsupportedSectorSize);
    }
    let img = mkfs_image();
    for (i, chunk) in img.chunks(512).enumerate() {
        dev.write_sectors(i as u64, chunk)?;
    }
    dev.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::MemDisk;
    use crate::fs::{self, FileSystem};

    fn mkfs(dev: &mut MemDisk) {
        super::mkfs(dev).unwrap();
    }

    fn disk() -> MemDisk {
        let mut d = MemDisk::new(BLOCKS as u64 * 2, 512);
        mkfs(&mut d);
        d
    }

    fn mounted() -> Ext2<MemDisk> {
        Ext2::mount(disk()).unwrap()
    }

    #[test]
    fn detect_finds_ext2() {
        let mut d = disk();
        assert_eq!(fs::detect(&mut d), Ok(fs::FsKind::Ext2));
        let mut m = fs::mount(d).unwrap();
        assert!(m.read_dir("/").unwrap().is_empty());
    }

    #[test]
    fn mount_rejects_garbage() {
        let d = MemDisk::new(64, 512);
        assert!(matches!(Ext2::mount(d), Err(Error::NotExt2)));
    }

    /// Reusing a free dir entry must never leave a stub shorter than a fixed
    /// entry behind: a 12-byte name in a 16-byte slot used to leave a 4-byte
    /// tail, which e2fsck reports as "directory corrupted".
    #[test]
    fn reuse_leaves_no_short_entry() {
        let mut fs = mounted();
        fs.create("/new.txt", 0x20).unwrap();
        fs.unlink("/new.txt").unwrap();
        fs.mkdir("/D").unwrap();
        fs.create("/D/F.TXT", 0x20).unwrap();
        let inode = fs.read_inode(ROOT_INO).unwrap();
        let bs = fs.block_size;
        let phys = fs.block_of(&inode, 0).unwrap();
        let mut b = alloc::vec![0u8; bs];
        fs.read_block(phys, &mut b).unwrap();
        let mut off = 0usize;
        while off < bs {
            let rec_len = le_u16(&b, off + 4) as usize;
            assert!(
                rec_len >= DIR_ENTRY_FIXED && rec_len.is_multiple_of(4),
                "rec_len {rec_len} at {off}"
            );
            off += rec_len;
        }
        assert_eq!(off, bs);
    }

    #[test]
    fn root_lookup_and_missing() {
        let mut fs = mounted();
        let root = fs.lookup("/").unwrap();
        assert!(root.is_dir());
        assert_eq!(root.first_cluster, ROOT_INO);
        assert_eq!(fs.lookup("/nope"), Err(Error::NotFound));
        assert!(fs.read_dir("/").unwrap().is_empty());
    }

    #[test]
    fn read_file_roundtrip_handbuilt() {
        // Hand-place a file: inode 11 + data block 20 + root dir entry.
        let mut d = disk();
        let mut img = mkfs_image();
        let content = b"hello ext2 read path";
        let data_blk = 20u32;
        let ino = 11u32;
        let ino_off =
            INODE_TABLE_BLOCK as usize * BS + ((ino - 1) as usize % INODES as usize) * 128;
        put16(&mut img, ino_off, MODE_REG | 0o644);
        put32(&mut img, ino_off + 4, content.len() as u32);
        put16(&mut img, ino_off + 26, 1);
        put32(&mut img, ino_off + 28, 2);
        put32(&mut img, ino_off + 40, data_blk);
        img[data_blk as usize * BS..data_blk as usize * BS + content.len()]
            .copy_from_slice(content);
        // root dir: shrink the free tail, insert "hello.txt" before it
        let dir = ROOT_DATA_BLOCK as usize * BS;
        let need = (DIR_ENTRY_FIXED + "hello.txt".len() + 3) & !3;
        let old_rec = le_u16(&img, dir + 24 + 4) as usize;
        // new entry at 24, free tail moves to 24+need and shrinks
        let at = dir + 24;
        put32(&mut img, at, ino);
        put16(&mut img, at + 4, need as u16);
        img[at + 6] = "hello.txt".len() as u8;
        img[at + 7] = FT_REG;
        img[at + 8..at + 8 + 9].copy_from_slice(b"hello.txt");
        let tail = at + need;
        put32(&mut img, tail, 0);
        put16(&mut img, tail + 4, (old_rec - need) as u16);
        // mark block 20 + inode 11 used
        img[BLOCK_BITMAP_BLK as usize * BS + 2] |= 0x10; // bit 20
        img[INODE_BITMAP_BLK as usize * BS + 1] |= 0x08; // inode 11 = bit 10
        for (i, chunk) in img.chunks(512).enumerate() {
            d.write_sectors(i as u64, chunk).unwrap();
        }
        let mut fs = Ext2::mount(d).unwrap();
        let entries = fs.read_dir("/").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "hello.txt");
        assert!(!entries[0].is_dir());
        assert_eq!(entries[0].size, content.len() as u64);
        let e = fs.lookup("/hello.txt").unwrap();
        let mut buf = alloc::vec![0u8; 64];
        let n = fs.read_inode_data(e.first_cluster, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], content);
        // offset read
        let n = fs.read_inode_data(e.first_cluster, 6, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"ext2 read path");
        // trait-level read via path
        let n = FileSystem::read_file(&mut fs, "/hello.txt", 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], content);
    }

    #[test]
    fn indirect_blocks_read() {
        // File in inode 11 spanning direct + single-indirect blocks.
        let mut img = mkfs_image();
        let ino = 11u32;
        let ind_blk = 30u32;
        let first_data = 40u32;
        let ppb = (BS / 4) as u32;
        let total = NDIR_BLOCKS as u32 + 3; // 12 direct + 3 via indirect
        let ino_off =
            INODE_TABLE_BLOCK as usize * BS + ((ino - 1) as usize % INODES as usize) * 128;
        put16(&mut img, ino_off, MODE_REG | 0o644);
        put32(&mut img, ino_off + 4, (total as usize * BS) as u32);
        put16(&mut img, ino_off + 26, 1);
        put32(&mut img, ino_off + 28, (total + 1) * 2);
        for i in 0..NDIR_BLOCKS {
            put32(&mut img, ino_off + 40 + i * 4, first_data + i as u32);
        }
        put32(&mut img, ino_off + 40 + IND_SINGLE * 4, ind_blk);
        for i in 0..3u32 {
            put32(
                &mut img,
                ind_blk as usize * BS + i as usize * 4,
                first_data + NDIR_BLOCKS as u32 + i,
            );
        }
        // fill the first bytes of every data block with its logical index
        for l in 0..total {
            let phys = first_data + l;
            for b in &mut img[phys as usize * BS..phys as usize * BS + 8] {
                *b = l as u8;
            }
        }
        let mut d = disk();
        for (i, chunk) in img.chunks(512).enumerate() {
            d.write_sectors(i as u64, chunk).unwrap();
        }
        let mut fs = Ext2::mount(d).unwrap();
        let mut buf = alloc::vec![0u8; 8];
        // last direct block
        let n = fs.read_inode_data(ino, 11 * BS as u64, &mut buf).unwrap();
        assert_eq!(n, 8);
        assert!(buf.iter().all(|&b| b == 11));
        // first indirect block (logical 12)
        let n = fs.read_inode_data(ino, 12 * BS as u64, &mut buf).unwrap();
        assert_eq!(n, 8);
        assert!(buf.iter().all(|&b| b == 12));
        let _ = ppb;
    }

    #[test]
    fn write_then_read_roundtrip() {
        let mut fs = mounted();
        fs.create("/hello.txt", 0).unwrap();
        let data = b"hello ext2 write path";
        let n = fs.write_at("/hello.txt", 0, data).unwrap();
        assert_eq!(n, data.len());
        let e = fs.lookup("/hello.txt").unwrap();
        assert_eq!(e.size, data.len() as u64);
        assert!(!e.is_dir());
        let mut buf = alloc::vec![0u8; 64];
        let n = fs.read_file("/hello.txt", 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], data);
        // offset read
        let n = fs.read_file("/hello.txt", 6, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"ext2 write path");
        // persists across remount
        let disk = fs.into_inner();
        let mut fs2 = Ext2::mount(disk).unwrap();
        let n = fs2.read_file("/hello.txt", 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], data);
        // read_dir lists it
        let entries = fs2.read_dir("/").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "hello.txt");
    }

    #[test]
    fn write_spans_indirect_blocks() {
        let mut fs = mounted();
        fs.create("/big.bin", 0).unwrap();
        // 12 direct blocks = 12 KiB; 20 KiB crosses into the single indirect
        let data: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        fs.write_at("/big.bin", 0, &data).unwrap();
        // overwrite the middle (inside the indirect region)
        fs.write_at("/big.bin", 15_000, &[0xAA; 100]).unwrap();
        let e = fs.lookup("/big.bin").unwrap();
        assert_eq!(e.size, 20_000);
        let mut buf = alloc::vec![0u8; 20_000];
        let n = fs.read_file("/big.bin", 0, &mut buf).unwrap();
        assert_eq!(n, 20_000);
        for (i, b) in buf.iter().enumerate() {
            let want = if (15_000..15_100).contains(&i) {
                0xAA
            } else {
                (i as u32 % 251) as u8
            };
            assert_eq!(*b, want, "mismatch at {i}");
        }
    }

    #[test]
    fn write_spans_double_indirect() {
        let mut fs = mounted();
        fs.create("/huge.bin", 0).unwrap();
        // 12 + 256 = 268 KiB fits direct+single; 300 KiB needs double indirect
        let total = 300 * BS;
        let data: Vec<u8> = (0..total as u32).map(|i| (i % 253) as u8).collect();
        fs.write_at("/huge.bin", 0, &data).unwrap();
        let e = fs.lookup("/huge.bin").unwrap();
        assert_eq!(e.size, total as u64);
        let mut buf = alloc::vec![0u8; 4096];
        // sample: start, direct/indirect boundary, double-indirect region, tail
        for off in [0usize, 12 * BS, 268 * BS, total - 4096] {
            let n = fs.read_file("/huge.bin", off as u64, &mut buf).unwrap();
            assert_eq!(n, 4096.min(total - off));
            for (i, b) in buf[..n].iter().enumerate() {
                assert_eq!(
                    *b,
                    ((off + i) as u32 % 253) as u8,
                    "mismatch at {}",
                    off + i
                );
            }
        }
    }

    /// truncate must free the blocks the file no longer needs -- including
    /// the indirect blocks that become empty -- and grow must zero-fill.
    #[test]
    fn truncate_frees_blocks_and_zero_fills() {
        let mut fs = mounted();
        fs.create("/t.bin", 0).unwrap();
        let ino = fs.lookup_ino("/t.bin").unwrap();
        // 300 KiB: direct + single + double indirect blocks in use
        let total = 300 * BS;
        let data: Vec<u8> = (0..total as u32).map(|i| (i % 253) as u8).collect();
        fs.write_at("/t.bin", 0, &data).unwrap();
        let used = fs.read_inode(ino).unwrap().blocks;
        assert!(used > 0);
        let free_full = fs.sb.free_blocks;
        let mut h = fs.open("/t.bin", false, 0).unwrap();
        // shrink into the direct-block region: indirect blocks must go away
        let spb = fs.sectors_per_block();
        fs.truncate_handle(&mut h, 2048).unwrap();
        assert_eq!(h.entry.size, 2048);
        let inode = fs.read_inode(ino).unwrap();
        assert_eq!(inode.size, 2048);
        assert_eq!(inode.block[IND_SINGLE], 0, "empty single indirect kept");
        assert_eq!(inode.block[IND_DOUBLE], 0, "empty double indirect kept");
        assert_eq!(inode.blocks, 2 * spb);
        // sb.free_blocks counts blocks, i_blocks counts 512-byte sectors
        assert_eq!(fs.sb.free_blocks, free_full + (used - inode.blocks) / spb);
        // grow again: the gap must read as zeros, not the old bytes
        fs.truncate_handle(&mut h, 3000).unwrap();
        let mut buf = alloc::vec![0u8; 4000];
        let n = fs.read_file("/t.bin", 0, &mut buf).unwrap();
        assert_eq!(n, 3000);
        assert_eq!(&buf[..2048], &data[..2048]);
        assert!(
            buf[2048..3000].iter().all(|b| *b == 0),
            "gap not zero-filled"
        );
        // truncate to 0 frees every block
        fs.truncate_handle(&mut h, 0).unwrap();
        let inode = fs.read_inode(ino).unwrap();
        assert_eq!(inode.size, 0);
        assert_eq!(inode.blocks, 0);
        assert_eq!(fs.sb.free_blocks, free_full + used / spb);
    }

    #[test]
    fn mkdir_nested_and_unlink() {
        let mut fs = mounted();
        fs.mkdir("/dir").unwrap();
        fs.create("/dir/b.txt", 0).unwrap();
        fs.write_at("/dir/b.txt", 0, b"nested").unwrap();
        assert!(fs.lookup("/dir/b.txt").is_ok());
        let mut buf = alloc::vec![0u8; 16];
        let n = fs.read_file("/dir/b.txt", 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"nested");
        assert!(fs
            .read_dir("/dir")
            .unwrap()
            .iter()
            .any(|e| e.name == "b.txt"));
        let d = fs.lookup("/dir").unwrap();
        assert!(d.is_dir());
        // rm of non-empty dir fails, then works after unlink
        assert!(fs.unlink("/dir").is_err());
        fs.unlink("/dir/b.txt").unwrap();
        assert_eq!(fs.lookup("/dir/b.txt"), Err(Error::NotFound));
        fs.unlink("/dir").unwrap();
        assert!(fs.read_dir("/").unwrap().is_empty());
        fs.flush().unwrap();
    }

    #[test]
    fn trait_mount_create_write_read_unlink() {
        // Exercise the auto-detected Box<dyn FileSystem> path end to end.
        let mut m = fs::mount(disk()).unwrap();
        let e = m.create("/via-trait.txt", 0).unwrap();
        assert_eq!(e.name, "via-trait.txt");
        let data = b"through the generic trait";
        assert_eq!(m.write_at("/via-trait.txt", 0, data).unwrap(), data.len());
        m.mkdir("/sub").unwrap();
        let mut buf = alloc::vec![0u8; 64];
        let n = m.read_file("/via-trait.txt", 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], data);
        assert!(m
            .read_dir("/")
            .unwrap()
            .iter()
            .any(|e| e.name == "sub" && e.is_dir()));
        m.unlink("/via-trait.txt").unwrap();
        assert_eq!(m.lookup("/via-trait.txt"), Err(Error::NotFound));
        m.flush().unwrap();
    }

    #[test]
    fn flush_updates_superblock_counts() {
        let mut fs = mounted();
        let free0 = fs.sb().free_blocks;
        let inodes0 = fs.sb().free_inodes;
        fs.create("/a.txt", 0).unwrap();
        fs.write_at("/a.txt", 0, &[0u8; 3000]).unwrap(); // 3 direct blocks
        fs.flush().unwrap();
        assert_eq!(fs.sb().free_blocks, free0 - 3);
        assert_eq!(fs.sb().free_inodes, inodes0 - 1);
        // on-disk superblock agrees after flush (superblock = sectors 2..3)
        let mut d = fs.into_inner();
        let mut sb = alloc::vec![0u8; 1024];
        d.read_sectors(2, &mut sb).unwrap();
        assert_eq!(le_u32(&sb, 12), free0 - 3);
        assert_eq!(le_u32(&sb, 16), inodes0 - 1);
    }

    #[test]
    fn extents_inode_unsupported() {
        let mut img = mkfs_image();
        let ino = 11u32;
        let ino_off =
            INODE_TABLE_BLOCK as usize * BS + ((ino - 1) as usize % INODES as usize) * 128;
        put32(&mut img, ino_off + 32, EXTENTS_FL); // i_flags
        let mut d = disk();
        for (i, chunk) in img.chunks(512).enumerate() {
            d.write_sectors(i as u64, chunk).unwrap();
        }
        let mut fs = Ext2::mount(d).unwrap();
        assert_eq!(fs.read_inode(ino), Err(Error::Unsupported));
    }

    /// A 1024-byte superblock buffer with the magic set and `patch` applied.
    fn sb_with(patch: impl FnOnce(&mut [u8])) -> Vec<u8> {
        let mut img = mkfs_image();
        let sb = &mut img[SB_OFF..SB_OFF + 1024];
        patch(sb);
        img
    }

    fn mount_img(img: &[u8]) -> Result<Ext2<MemDisk>, Error> {
        let mut d = MemDisk::new((img.len() / 512) as u64, 512);
        for (i, chunk) in img.chunks(512).enumerate() {
            d.write_sectors(i as u64, chunk).unwrap();
        }
        Ext2::mount(d)
    }

    #[test]
    fn parse_rejects_bad_superblock_fields() {
        // inode_size not a power of two / larger than the block: read_inode's
        // `buf[off..off+inode_size]` would slice past the block (panic)
        let img = sb_with(|sb| put16(sb, 88, 200));
        assert!(matches!(mount_img(&img), Err(Error::NotExt2)));
        let img = sb_with(|sb| put16(sb, 88, 2048));
        assert!(matches!(mount_img(&img), Err(Error::NotExt2)));
        // bitmap fields larger than one bitmap block: bitmap_get/set would
        // index past the block (panic)
        let img = sb_with(|sb| put32(sb, 32, 0xFFFF_FFFF));
        assert!(matches!(mount_img(&img), Err(Error::NotExt2)));
        let img = sb_with(|sb| put32(sb, 40, 0xFFFF_FFFF));
        assert!(matches!(mount_img(&img), Err(Error::NotExt2)));
        // more inodes than groups can hold
        let img = sb_with(|sb| put32(sb, 0, 1_000_000));
        assert!(matches!(mount_img(&img), Err(Error::Corrupt)));
    }

    #[test]
    fn corrupt_dir_entry_is_error_not_panic() {
        // rec_len of the first root entry extends past the block
        let img = sb_with(|_| {});
        let mut img = img;
        put16(&mut img, ROOT_DATA_BLOCK as usize * BS + 4, 5000);
        let mut fs = mount_img(&img).unwrap();
        assert_eq!(fs.read_dir_raw(ROOT_INO), Err(Error::Io));
        // rec_len smaller than the fixed part
        let mut img = sb_with(|_| {});
        put16(&mut img, ROOT_DATA_BLOCK as usize * BS + 4, 4);
        let mut fs = mount_img(&img).unwrap();
        assert_eq!(fs.read_dir_raw(ROOT_INO), Err(Error::Io));
    }

    #[test]
    fn huge_offsets_are_rejected() {
        let mut fs = mounted();
        fs.create("/a.txt", 0).unwrap();
        fs.write_at("/a.txt", 0, b"x").unwrap();
        assert_eq!(
            fs.write_at("/a.txt", u64::MAX - 1, &[0u8; 4]),
            Err(Error::NoSpace)
        );
        let mut buf = [0u8; 8];
        // plain huge read offset past EOF returns 0
        assert_eq!(fs.read_file("/a.txt", 100, &mut buf).unwrap(), 0);
        // corrupt inode claiming a u64::MAX size: an offset past the u32
        // block-index range must error, not alias to a low block
        let mut img = mkfs_image();
        let ino_off = INODE_TABLE_BLOCK as usize * BS + 10 * 128; // inode 11
        put16(&mut img, ino_off, MODE_REG | 0o644);
        put32(&mut img, ino_off + 4, u32::MAX);
        put32(&mut img, ino_off + 108, u32::MAX); // i_dir_acl = size high
        let mut fs = mount_img(&img).unwrap();
        assert_eq!(
            fs.read_inode_data(11, u64::MAX - 1, &mut buf),
            Err(Error::NoSpace)
        );
    }
}
