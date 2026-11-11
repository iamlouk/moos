//! ext2 driver — one FS in the generic moos-fs crate. Read path first:
//! superblock/group-descriptor/inode parse, classic 12+3 block map, dir
//! entries. Extent-based (ext4) inodes are rejected with Error::Unsupported.
//! On-disk layout reference: linux/fs/ext2/{super.c,inode.c,dir.c,namei.c}.

use crate::block::BlockDevice;
use crate::fs::ATTR_DIRECTORY;
use crate::Error;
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

const REV_DYNAMIC: u32 = 1;
const INCOMPAT_FILETYPE: u32 = 0x0002;
const INCOMPAT_SUPPORTED: u32 = INCOMPAT_FILETYPE;
const EXTENTS_FL: u32 = 0x0008_0000;

const DIR_ENTRY_FIXED: usize = 8; // inode + rec_len + name_len + file_type

fn le_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn le_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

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
        if sb.log_block_size > 3
            || sb.blocks_per_group == 0
            || sb.inodes_per_group == 0
            || sb.inode_size < GOOD_OLD_INODE_SIZE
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

    pub fn is_dir(&self) -> bool {
        self.mode & MODE_TYPE_MASK == MODE_DIR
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
        if block_size % ss != 0 || block_size > dev.num_sectors() as usize * ss {
            return Err(Error::UnsupportedSectorSize);
        }
        let gdt_block = (SUPERBLOCK_BYTE_OFFSET / block_size) as u32 + 1;
        Ok(Ext2 {
            dev,
            sb,
            block_size,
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
        if lba + buf.len() as u64 / ss > self.dev.num_sectors() {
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

    /// Read up to `buf.len()` bytes of inode `ino` at `offset`; returns count.
    pub fn read_inode_data(&mut self, ino: u32, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let inode = self.read_inode(ino)?;
        if inode.is_dir() {
            return Err(Error::IsADirectory);
        }
        if offset >= inode.size {
            return Ok(0);
        }
        let want = (inode.size - offset).min(buf.len() as u64) as usize;
        let bs = self.block_size;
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
                if dino != 0
                    && name_len > 0
                    && off + DIR_ENTRY_FIXED + name_len <= off + rec_len
                {
                    let name = String::from_utf8_lossy(&b[off + 8..off + 8 + name_len]).into_owned();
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
    fn write_at(&mut self, _path: &str, _offset: u64, _data: &[u8]) -> Result<usize, Error> {
        Err(Error::Unsupported) // write path lands next
    }
    fn create(&mut self, _path: &str, _attr: u8) -> Result<crate::fs::DirEntry, Error> {
        Err(Error::Unsupported)
    }
    fn mkdir(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    fn unlink(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.dev.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::MemDisk;
    use crate::fs::{self, FileSystem};

    const MODE_REG: u16 = 0x8000;
    const FT_REG: u8 = 1;
    const FT_DIR: u8 = 2;

    // Minimal hand-built ext2 image: 1 KiB blocks, one group.
    const BS: usize = 1024;
    const BLOCKS: u32 = 4096; // 4 MiB
    const INODES: u32 = 32;
    const INODE_TABLE_BLOCK: u32 = 5;
    const INODE_TABLE_BLOCKS: u32 = 4; // 32 inodes * 128 B / 1 KiB
    const ROOT_DATA_BLOCK: u32 = INODE_TABLE_BLOCK + INODE_TABLE_BLOCKS; // 9
    const USED_BLOCKS: u32 = ROOT_DATA_BLOCK + 1; // blocks 0..=9
    const SB_OFF: usize = 1024;
    const GDT_OFF: usize = 2 * BS;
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
        put32(sb, 20, 1); // s_first_data_block (1 KiB blocks)
        put32(sb, 24, 0); // s_log_block_size -> 1024
        put32(sb, 32, 8192); // s_blocks_per_group
        put32(sb, 36, 8192); // s_frags_per_group
        put32(sb, 40, INODES); // s_inodes_per_group
        put16(sb, 56, SUPER_MAGIC);
        put16(sb, 58, 1); // s_state = clean
        put32(sb, 76, REV_DYNAMIC);
        put32(sb, 84, 11); // s_first_ino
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
        // bitmaps: blocks/inodes 0..=9 used
        img[BLOCK_BITMAP_BLK as usize * BS] = 0xFF;
        img[BLOCK_BITMAP_BLK as usize * BS + 1] = 0x03;
        img[INODE_BITMAP_BLK as usize * BS] = 0xFF;
        img[INODE_BITMAP_BLK as usize * BS + 1] = 0x03;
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

    fn mkfs(dev: &mut MemDisk) {
        let img = mkfs_image();
        for (i, chunk) in img.chunks(512).enumerate() {
            dev.write_sectors(i as u64, chunk).unwrap();
        }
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
        let ino_off = INODE_TABLE_BLOCK as usize * BS + ((ino - 1) as usize % INODES as usize) * 128;
        put16(&mut img, ino_off, MODE_REG | 0o644);
        put32(&mut img, ino_off + 4, content.len() as u32);
        put16(&mut img, ino_off + 26, 1);
        put32(&mut img, ino_off + 28, 2);
        put32(&mut img, ino_off + 40, data_blk);
        img[data_blk as usize * BS..data_blk as usize * BS + content.len()].copy_from_slice(content);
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
        let ino_off = INODE_TABLE_BLOCK as usize * BS + ((ino - 1) as usize % INODES as usize) * 128;
        put16(&mut img, ino_off, MODE_REG | 0o644);
        put32(&mut img, ino_off + 4, (total as usize * BS) as u32);
        put16(&mut img, ino_off + 26, 1);
        put32(&mut img, ino_off + 28, (total + 1) * 2);
        for i in 0..NDIR_BLOCKS {
            put32(&mut img, ino_off + 40 + i * 4, first_data + i as u32);
        }
        put32(&mut img, ino_off + 40 + IND_SINGLE * 4, ind_blk);
        for i in 0..3u32 {
            put32(&mut img, ind_blk as usize * BS + i as usize * 4, first_data + NDIR_BLOCKS as u32 + i);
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
    fn extents_inode_unsupported() {
        let mut img = mkfs_image();
        let ino = 11u32;
        let ino_off = INODE_TABLE_BLOCK as usize * BS + ((ino - 1) as usize % INODES as usize) * 128;
        put32(&mut img, ino_off + 32, EXTENTS_FL); // i_flags
        let mut d = disk();
        for (i, chunk) in img.chunks(512).enumerate() {
            d.write_sectors(i as u64, chunk).unwrap();
        }
        let mut fs = Ext2::mount(d).unwrap();
        assert_eq!(fs.read_inode(ino), Err(Error::Unsupported));
    }
}
