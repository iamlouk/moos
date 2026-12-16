//! FAT16 driver (8.3 names, read+write) — one FS in the generic moos-fs crate.
//! Shares the 32-byte dir entry + 8.3 naming with fat32; differs in the BPB:
//! 16-bit FAT entries and a fixed-size root directory region (no root cluster).

use crate::block::BlockDevice;
use crate::fat32::{to_short_name, DirEntry};
use crate::fs::{le_u16, le_u32, ATTR_DIRECTORY, ATTR_LFN, ATTR_VOLUME_ID, BOOT_SIGNATURE};
use crate::Error;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

pub const FS_TYPE_FAT16: &[u8; 8] = b"FAT16   ";
/// Cluster-count bounds from the MS spec: below 4085 a volume is FAT12, at or
/// above 65525 ([`crate::fat32::FAT32_MIN_CLUSTERS`]) it is FAT32.
pub const FAT16_MIN_CLUSTERS: u32 = 4085;
/// 16-bit FAT entries >= this are end-of-chain; 0xFFF7 marks a bad cluster.
const CLUSTER_EOF_MIN: u16 = 0xFFF8;
const CLUSTER_BAD: u16 = 0xFFF7;

const DIR_ENTRY_SIZE: usize = 32;
const DIR_END: u8 = 0x00;
const DIR_DELETED: u8 = 0xE5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bpb {
    pub bytes_per_sector: u16,
    pub sectors_per_cluster: u8,
    pub reserved_sectors: u16,
    pub num_fats: u8,
    pub root_entries: u16,
    pub total_sectors: u32,
    pub fat_size_16: u16,
}

impl Bpb {
    /// Parse + validate a 512-byte boot sector; rejects non-FAT16 volumes.
    pub fn parse(sector0: &[u8]) -> Result<Bpb, Error> {
        if sector0.len() < 512 || le_u16(sector0, 510) != BOOT_SIGNATURE {
            return Err(Error::BadBootSignature);
        }
        let bps = le_u16(sector0, 11);
        if !(512..=4096).contains(&bps) || !bps.is_power_of_two() {
            return Err(Error::UnsupportedSectorSize);
        }
        let spc = sector0[13];
        if spc == 0 || !spc.is_power_of_two() {
            return Err(Error::NotFat16);
        }
        let fat_size_16 = le_u16(sector0, 22);
        if fat_size_16 == 0 {
            return Err(Error::NotFat16); // FAT32 has fat_size_16 == 0
        }
        let root_entries = le_u16(sector0, 17);
        let total = {
            let t16 = le_u16(sector0, 19) as u32;
            if t16 != 0 {
                t16
            } else {
                le_u32(sector0, 32)
            }
        };
        let bpb = Bpb {
            bytes_per_sector: bps,
            sectors_per_cluster: spc,
            reserved_sectors: le_u16(sector0, 14),
            num_fats: sector0[16],
            root_entries,
            total_sectors: total,
            fat_size_16,
        };
        if bpb.num_fats == 0 || bpb.reserved_sectors == 0 || bpb.root_entries == 0 {
            return Err(Error::NotFat16);
        }
        // u64 math: a corrupt image can make the data start overflow u32.
        let data_start = bpb.reserved_sectors as u64
            + bpb.num_fats as u64 * bpb.fat_size_16 as u64
            + bpb.root_dir_sectors() as u64;
        if data_start >= bpb.total_sectors as u64 {
            return Err(Error::Corrupt);
        }
        let clusters = (bpb.total_sectors as u64 - data_start) / bpb.sectors_per_cluster as u64;
        if !(FAT16_MIN_CLUSTERS..crate::fat32::FAT32_MIN_CLUSTERS).contains(&(clusters as u32))
            || clusters > u32::MAX as u64
        {
            return Err(Error::NotFat16); // FAT12 (< 4085) or FAT32 (>= 65525)
        }
        Ok(bpb)
    }

    pub fn fat_start_sector(&self) -> u32 {
        self.reserved_sectors as u32
    }
    pub fn root_dir_start_sector(&self) -> u32 {
        self.reserved_sectors as u32 + self.num_fats as u32 * self.fat_size_16 as u32
    }
    /// The root directory is a fixed region of ceil(root_entries*32 / bps) sectors.
    pub fn root_dir_sectors(&self) -> u32 {
        (self.root_entries as u32 * DIR_ENTRY_SIZE as u32).div_ceil(self.bytes_per_sector as u32)
    }
    pub fn data_start_sector(&self) -> u32 {
        self.root_dir_start_sector() + self.root_dir_sectors()
    }
    /// Number of data clusters; only meaningful after [`Bpb::parse`] accepted.
    pub fn cluster_count(&self) -> u32 {
        let data_start = self.reserved_sectors as u64
            + self.num_fats as u64 * self.fat_size_16 as u64
            + self.root_dir_sectors() as u64;
        ((self.total_sectors as u64 - data_start) / self.sectors_per_cluster as u64) as u32
    }
    /// First sector of a data cluster (cluster >= 2).
    pub fn cluster_to_sector(&self, cluster: u32) -> u64 {
        self.data_start_sector() as u64 + (cluster as u64 - 2) * self.sectors_per_cluster as u64
    }
    /// Sector holding the 16-bit FAT entry for `cluster` + offset within it.
    pub fn fat_entry_loc(&self, cluster: u32) -> (u64, usize) {
        let bps = self.bytes_per_sector as u64;
        let off = cluster as u64 * 2;
        (
            self.fat_start_sector() as u64 + off / bps,
            (off % bps) as usize,
        )
    }
}

/// A directory is either the fixed root region or a cluster chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirLoc {
    Root,
    Cluster(u32),
}

/// A writable directory slot: absolute sector + byte offset of a 32-byte entry.
struct Slot {
    sector: u64,
    off: usize,
    exists: bool,
}

/// Parse 32-byte entries from `buf` into `out`; returns true when a DIR_END
/// marker was hit (no live entries follow in this directory).
fn parse_entries(buf: &[u8], out: &mut Vec<DirEntry>) -> bool {
    for chunk in buf.chunks(DIR_ENTRY_SIZE) {
        match chunk[0] {
            DIR_END => return true,
            DIR_DELETED => continue,
            _ => {}
        }
        let attr = chunk[11];
        if attr & ATTR_LFN == ATTR_LFN || attr & ATTR_VOLUME_ID != 0 {
            continue; // LFN entries + volume label skipped (v1: 8.3 only)
        }
        if &chunk[0..11] == b".          " || &chunk[0..11] == b"..         " {
            continue; // dot entries are not real content
        }
        let mut name = [0u8; 11];
        name.copy_from_slice(&chunk[0..11]);
        out.push(DirEntry {
            name,
            attr,
            first_cluster: u16::from_le_bytes([chunk[26], chunk[27]]) as u32
                | (u16::from_le_bytes([chunk[20], chunk[21]]) as u32) << 16,
            size: u32::from_le_bytes([chunk[28], chunk[29], chunk[30], chunk[31]]),
        });
    }
    false
}

pub struct Fat16<B: BlockDevice> {
    dev: B,
    bpb: Bpb,
}

impl<B: BlockDevice> Fat16<B> {
    pub fn mount(mut dev: B) -> Result<Self, Error> {
        let ss = dev.sector_size() as usize;
        let mut sector = alloc::vec![0u8; ss];
        dev.read_sectors(0, &mut sector)?;
        let bpb = Bpb::parse(&sector)?;
        if bpb.bytes_per_sector as usize != ss {
            return Err(Error::UnsupportedSectorSize);
        }
        if bpb.total_sectors as u64 > dev.num_sectors() {
            return Err(Error::Corrupt); // BPB claims more sectors than the device has
        }
        Ok(Fat16 { dev, bpb })
    }

    pub fn bpb(&self) -> &Bpb {
        &self.bpb
    }

    pub fn into_inner(self) -> B {
        self.dev
    }

    fn read_at(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        let nsec = buf.len() as u64 / ss;
        if !(buf.len() as u64).is_multiple_of(ss)
            || lba
                .checked_add(nsec)
                .is_none_or(|e| e > self.dev.num_sectors())
        {
            return Err(Error::Io);
        }
        self.dev.read_sectors(lba, buf)
    }

    fn write_sector_at(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        let nsec = buf.len() as u64 / ss;
        if !(buf.len() as u64).is_multiple_of(ss)
            || lba
                .checked_add(nsec)
                .is_none_or(|e| e > self.dev.num_sectors())
        {
            return Err(Error::Io);
        }
        self.dev.write_sectors(lba, buf)
    }

    /// 16-bit FAT entry for `cluster`.
    pub fn fat_entry(&mut self, cluster: u32) -> Result<u16, Error> {
        let (sector, off) = self.bpb.fat_entry_loc(cluster);
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        Ok(u16::from_le_bytes([buf[off], buf[off + 1]]))
    }

    /// Cluster chain starting at `first`, terminating at EOF/bad (loop-guarded).
    pub fn chain(&mut self, first: u32) -> Result<Vec<u32>, Error> {
        let mut out = Vec::new();
        if first < 2 {
            return Ok(out); // 0/1 = no cluster (empty file)
        }
        let max = self.bpb.cluster_count() + 2;
        if !(2..max).contains(&first) {
            return Err(Error::Corrupt);
        }
        let mut c = first;
        while (2..max).contains(&c) {
            out.push(c);
            // a chain can never be longer than the cluster count; this bound
            // also terminates FAT loops (e.g. 3 -> 4 -> 3)
            if out.len() as u32 >= max {
                return Err(Error::Corrupt);
            }
            let next = self.fat_entry(c)? as u32;
            if next >= CLUSTER_EOF_MIN as u32 || next == CLUSTER_BAD as u32 {
                break;
            }
            if !(2..max).contains(&next) {
                return Err(Error::Corrupt);
            }
            c = next;
        }
        Ok(out)
    }

    fn read_cluster(&mut self, cluster: u32, buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        if buf.len() != ss * spc {
            return Err(Error::Io);
        }
        self.read_at(self.bpb.cluster_to_sector(cluster), buf)
    }

    /// All live entries of a directory (root region or cluster chain).
    fn read_dir_loc(&mut self, dir: DirLoc) -> Result<Vec<DirEntry>, Error> {
        let ss = self.dev.sector_size() as usize;
        let mut out = Vec::new();
        match dir {
            DirLoc::Root => {
                let start = self.bpb.root_dir_start_sector() as u64;
                let mut buf = alloc::vec![0u8; ss];
                for s in 0..self.bpb.root_dir_sectors() as u64 {
                    self.read_at(start + s, &mut buf)?;
                    if parse_entries(&buf, &mut out) {
                        break;
                    }
                }
            }
            DirLoc::Cluster(c) => {
                let spc = self.bpb.sectors_per_cluster as usize;
                let mut cluster_buf = alloc::vec![0u8; ss * spc];
                'clusters: for c in self.chain(c)? {
                    self.read_cluster(c, &mut cluster_buf)?;
                    if parse_entries(&cluster_buf, &mut out) {
                        break 'clusters;
                    }
                }
            }
        }
        Ok(out)
    }

    /// Look up `path` ("/" or "a/b/c", 8.3 names, case-insensitive-ish).
    pub fn lookup(&mut self, path: &str) -> Result<DirEntry, Error> {
        let mut loc = DirLoc::Root;
        let mut result = None;
        for comp in path.split('/').filter(|s| !s.is_empty()) {
            let entries = self.read_dir_loc(loc)?;
            let want = to_short_name(comp);
            let entry = entries
                .into_iter()
                .find(|e| e.name == want)
                .ok_or(Error::NotFound)?;
            if entry.is_dir() {
                if entry.first_cluster < 2 {
                    return Err(Error::Corrupt);
                }
                loc = DirLoc::Cluster(entry.first_cluster);
            }
            result = Some(entry);
        }
        match result {
            Some(e) => Ok(e),
            // "/" itself: synthesize the root directory entry (no cluster)
            None => Ok(DirEntry {
                name: *b"/          ",
                attr: ATTR_DIRECTORY,
                first_cluster: 0,
                size: 0,
            }),
        }
    }

    /// Read up to `buf.len()` bytes of a file at `offset`; returns bytes read.
    pub fn read_file(
        &mut self,
        entry: &DirEntry,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        if entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        self.read_entry(entry.first_cluster, entry.size as u64, offset, buf)
    }

    /// Read by entry identity (first cluster + size), not by path — the
    /// core of handle-based reads (works after the path was unlinked).
    pub fn read_entry(
        &mut self,
        first_cluster: u32,
        size: u64,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        if offset >= size {
            return Ok(0);
        }
        let want = (size - offset).min(buf.len() as u64) as usize;
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let cluster_bytes = ss * spc;
        let mut done = 0usize;
        if first_cluster >= 2 {
            for c in self.chain(first_cluster)? {
                let rel = offset + done as u64;
                let in_cluster = rel as usize % cluster_bytes;
                let n = (cluster_bytes - in_cluster).min(want - done);
                let mut cbuf = alloc::vec![0u8; cluster_bytes];
                self.read_cluster(c, &mut cbuf)?;
                buf[done..done + n].copy_from_slice(&cbuf[in_cluster..in_cluster + n]);
                done += n;
                if done == want {
                    break;
                }
            }
        }
        Ok(done)
    }

    /// Set a 16-bit FAT entry, mirrored to all FATs.
    pub fn set_fat(&mut self, cluster: u32, val: u16) -> Result<(), Error> {
        let (sec, off) = self.bpb.fat_entry_loc(cluster);
        let ss = self.dev.sector_size() as usize;
        let fat0 = self.bpb.fat_start_sector() as u64;
        for fat in 0..self.bpb.num_fats as u64 {
            let s = fat0 + fat * self.bpb.fat_size_16 as u64 + (sec - fat0);
            let mut buf = alloc::vec![0u8; ss];
            self.read_at(s, &mut buf)?;
            buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
            self.write_sector_at(s, &buf)?;
        }
        Ok(())
    }

    /// Allocate a free cluster (marked EOF); Err(NoSpace) when full.
    pub fn alloc_cluster(&mut self) -> Result<u32, Error> {
        let max = self.bpb.cluster_count() + 2;
        for c in 2..max {
            if self.fat_entry(c)? == 0 {
                self.set_fat(c, CLUSTER_EOF_MIN)?;
                // zero the whole cluster so file tails read back as zeros
                let ss = self.dev.sector_size() as usize;
                let zero = alloc::vec![0u8; ss * self.bpb.sectors_per_cluster as usize];
                self.write_sector_at(self.bpb.cluster_to_sector(c), &zero)?;
                return Ok(c);
            }
        }
        Err(Error::NoSpace)
    }

    fn free_chain(&mut self, first: u32) -> Result<(), Error> {
        for c in self.chain(first)? {
            self.set_fat(c, 0)?;
        }
        Ok(())
    }

    /// Extend the chain of `first` until it covers `needed_bytes`; returns the chain.
    fn ensure_chain(&mut self, first: u32, needed_bytes: u64) -> Result<Vec<u32>, Error> {
        let cb = (self.dev.sector_size() as u64) * (self.bpb.sectors_per_cluster as u64);
        let mut chain = self.chain(first)?;
        while (chain.len() as u64) * cb < needed_bytes {
            let c = self.alloc_cluster()?;
            self.set_fat(*chain.last().unwrap(), c as u16)?;
            chain.push(c);
        }
        Ok(chain)
    }

    /// Zero the bytes in `[from, to)` of a file whose clusters are `chain`
    /// (the chain must already cover `to`).
    fn zero_range(&mut self, chain: &[u32], from: u64, to: u64) -> Result<(), Error> {
        let ss = self.dev.sector_size() as usize;
        let cb = ss * self.bpb.sectors_per_cluster as usize;
        let mut pos = from;
        while pos < to {
            let idx = (pos / cb as u64) as usize;
            let start = (pos % cb as u64) as usize;
            let n = (cb - start).min((to - pos) as usize);
            let Some(&c) = chain.get(idx) else {
                return Err(Error::Corrupt);
            };
            let mut buf = alloc::vec![0u8; cb];
            self.read_cluster(c, &mut buf)?;
            buf[start..start + n].fill(0);
            self.write_sector_at(self.bpb.cluster_to_sector(c), &buf)?;
            pos += n as u64;
        }
        Ok(())
    }

    /// Set the size of `entry` (a file in dir `dir`): shrink frees the tail
    /// clusters and terminates the chain, grow allocates zero-filled clusters.
    /// Returns (first cluster, new size); the dir entry is only rewritten with
    /// `persist` (a handle unlinked while open has no live entry).
    fn truncate_impl(
        &mut self,
        dir: DirLoc,
        name: &[u8; 11],
        entry: &crate::fs::DirEntry,
        size: u64,
        persist: bool,
    ) -> Result<(u32, u64), Error> {
        if entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        if size > u32::MAX as u64 {
            return Err(Error::NoSpace); // FAT sizes are 32-bit
        }
        let old = entry.size;
        if size == old {
            return Ok((entry.first_cluster, old));
        }
        let ss = self.dev.sector_size() as u64;
        let cb = ss * self.bpb.sectors_per_cluster as u64;
        let mut first = entry.first_cluster;
        if size == 0 {
            // publish the empty entry BEFORE the chain becomes free, so a
            // failure in between leaks clusters instead of corrupting the FS
            if persist {
                self.update_entry(dir, name, 0, 0)?;
            }
            if first >= 2 {
                self.free_chain(first)?;
            }
            return Ok((0, 0));
        }
        if first < 2 {
            first = self.alloc_cluster()?;
        }
        let chain = self.ensure_chain(first, size)?;
        if size > old {
            self.zero_range(&chain, old, size)?;
        }
        if persist {
            self.update_entry(dir, name, first, size as u32)?;
        }
        let keep = size.div_ceil(cb) as usize;
        if chain.len() > keep {
            self.set_fat(chain[keep - 1], CLUSTER_EOF_MIN)?;
            for &c in &chain[keep..] {
                self.set_fat(c, 0)?;
            }
        }
        Ok((first, size))
    }

    fn entry_bytes(name: &[u8; 11], attr: u8, cluster: u32, size: u32) -> [u8; DIR_ENTRY_SIZE] {
        let mut e = [0u8; DIR_ENTRY_SIZE];
        e[0..11].copy_from_slice(name);
        e[11] = attr;
        e[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        e[28..32].copy_from_slice(&size.to_le_bytes());
        e
    }

    /// Locate a writable dir slot: existing entry with `name`, else first free.
    /// The root region is fixed-size (full => NoSpace); cluster dirs grow by
    /// one cluster when no slot is free. A free slot is only a CANDIDATE: a
    /// deleted entry before `name` must not hide it, so the whole directory is
    /// scanned before falling back to it.
    fn dir_slot(&mut self, dir: DirLoc, name: &[u8; 11]) -> Result<Slot, Error> {
        let ss = self.dev.sector_size() as usize;
        match dir {
            DirLoc::Root => {
                let start = self.bpb.root_dir_start_sector() as u64;
                let mut buf = alloc::vec![0u8; ss];
                let mut free: Option<Slot> = None;
                for i in 0..self.bpb.root_entries as u64 {
                    let byte = i * DIR_ENTRY_SIZE as u64;
                    let sector = start + byte / ss as u64;
                    let off = (byte % ss as u64) as usize;
                    self.read_at(sector, &mut buf)?;
                    let chunk = &buf[off..off + DIR_ENTRY_SIZE];
                    if &chunk[0..11] == name {
                        return Ok(Slot {
                            sector,
                            off,
                            exists: true,
                        });
                    }
                    if free.is_none() && (chunk[0] == DIR_END || chunk[0] == DIR_DELETED) {
                        free = Some(Slot {
                            sector,
                            off,
                            exists: false,
                        });
                    }
                }
                free.ok_or(Error::NoSpace) // root directory is full and cannot grow
            }
            DirLoc::Cluster(dir_cluster) => {
                let spc = self.bpb.sectors_per_cluster as usize;
                let cb = ss * spc;
                let chain = self.chain(dir_cluster)?;
                let mut free: Option<Slot> = None;
                for &c in &chain {
                    let mut buf = alloc::vec![0u8; cb];
                    self.read_cluster(c, &mut buf)?;
                    for (i, chunk) in buf.chunks(DIR_ENTRY_SIZE).enumerate() {
                        let slot = Slot {
                            sector: self.bpb.cluster_to_sector(c)
                                + (i * DIR_ENTRY_SIZE / ss) as u64,
                            off: (i * DIR_ENTRY_SIZE) % ss,
                            exists: true,
                        };
                        if &chunk[0..11] == name {
                            return Ok(slot);
                        }
                        if free.is_none() && (chunk[0] == DIR_END || chunk[0] == DIR_DELETED) {
                            free = Some(Slot {
                                exists: false,
                                ..slot
                            });
                        }
                    }
                }
                if let Some(slot) = free {
                    return Ok(slot);
                }
                // no free slot: extend the directory by one cluster
                let c = self.alloc_cluster()?;
                let last = *chain.last().unwrap();
                self.set_fat(last, c as u16)?;
                Ok(Slot {
                    sector: self.bpb.cluster_to_sector(c),
                    off: 0,
                    exists: false,
                })
            }
        }
    }

    fn write_entry(
        &mut self,
        dir: DirLoc,
        name: &[u8; 11],
        entry: &[u8; DIR_ENTRY_SIZE],
    ) -> Result<(), Error> {
        let slot = self.dir_slot(dir, name)?;
        if slot.exists {
            return Err(Error::Io); // caller must check existence first
        }
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(slot.sector, &mut buf)?;
        buf[slot.off..slot.off + DIR_ENTRY_SIZE].copy_from_slice(entry);
        self.write_sector_at(slot.sector, &buf)
    }

    /// Update cluster/size of an existing dir entry.
    fn update_entry(
        &mut self,
        dir: DirLoc,
        name: &[u8; 11],
        cluster: u32,
        size: u32,
    ) -> Result<(), Error> {
        let slot = self.dir_slot(dir, name)?;
        if !slot.exists {
            return Err(Error::NotFound);
        }
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(slot.sector, &mut buf)?;
        buf[slot.off + 20..slot.off + 22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        buf[slot.off + 26..slot.off + 28].copy_from_slice(&(cluster as u16).to_le_bytes());
        buf[slot.off + 28..slot.off + 32].copy_from_slice(&size.to_le_bytes());
        self.write_sector_at(slot.sector, &buf)
    }

    /// Split "/a/b/c" into (parent dir loc path, short name).
    fn split_parent(path: &str) -> (String, [u8; 11]) {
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
        (parent, to_short_name(name))
    }

    fn parent_loc(&mut self, parent_path: &str) -> Result<DirLoc, Error> {
        if parent_path == "/" {
            Ok(DirLoc::Root)
        } else {
            let e = self.lookup(parent_path)?;
            if !e.is_dir() {
                return Err(Error::NotADirectory);
            }
            Ok(DirLoc::Cluster(e.first_cluster))
        }
    }

    /// Create a file/dir entry (no cluster yet); returns the existing entry if present.
    pub fn create(&mut self, path: &str, attr: u8) -> Result<DirEntry, Error> {
        let (parent, name) = Self::split_parent(path);
        if let Ok(e) = self.lookup(path) {
            return Ok(e);
        }
        let dir = self.parent_loc(&parent)?;
        let entry = DirEntry {
            name,
            attr,
            first_cluster: 0,
            size: 0,
        };
        self.write_entry(dir, &name, &Self::entry_bytes(&name, attr, 0, 0))?;
        Ok(entry)
    }

    /// Write `data` at `offset` in the file at `path`, growing the chain as needed.
    pub fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let e = self.lookup(path)?;
        if e.is_dir() {
            return Err(Error::IsADirectory);
        }
        let (parent, name) = Self::split_parent(path);
        let dir = self.parent_loc(&parent)?;
        let e: crate::fs::DirEntry = e.into();
        let (done, _, _) = self.write_impl(dir, &name, &e, offset, data, true)?;
        Ok(done)
    }

    /// Write by entry identity (parent dir + short name + entry
    /// snapshot); returns (bytes written, new first cluster, new size).
    /// With `persist`, the dir entry is updated on disk; without it
    /// (handle unlinked while open — the entry slot is already marked
    /// deleted), only the handle's snapshot changes.
    fn write_impl(
        &mut self,
        dir: DirLoc,
        name: &[u8; 11],
        entry: &crate::fs::DirEntry,
        offset: u64,
        data: &[u8],
        persist: bool,
    ) -> Result<(usize, u32, u64), Error> {
        let size = entry.size;
        let mut first = entry.first_cluster;
        if first < 2 {
            first = self.alloc_cluster()?;
            if persist {
                self.update_entry(dir, name, first, 0)?;
            }
        }
        // FAT file sizes are u32; refuse offsets/writes past that (and the
        // u64 overflow case) instead of truncating the size field.
        let needed = offset
            .checked_add(data.len() as u64)
            .filter(|n| *n <= u32::MAX as u64)
            .ok_or(Error::NoSpace)?;
        let chain = self.ensure_chain(first, needed)?;
        if offset > size {
            self.zero_range(&chain, size, offset)?; // a write past EOF leaves zeros
        }
        let ss = self.dev.sector_size() as usize;
        let cb = ss * self.bpb.sectors_per_cluster as usize;
        let skip = (offset as usize) / cb;
        let mut done = 0usize;
        for &c in chain.iter().skip(skip) {
            if done >= data.len() {
                break;
            }
            let start_in_cluster = if done == 0 { (offset as usize) % cb } else { 0 };
            let n = (cb - start_in_cluster).min(data.len() - done);
            let mut buf = alloc::vec![0u8; cb];
            self.read_cluster(c, &mut buf)?;
            buf[start_in_cluster..start_in_cluster + n].copy_from_slice(&data[done..done + n]);
            self.write_sector_at(self.bpb.cluster_to_sector(c), &buf)?;
            done += n;
        }
        let new_size = if needed > size { needed } else { size };
        if needed > size && persist {
            self.update_entry(dir, name, first, needed as u32)?;
        }
        Ok((done, first, new_size))
    }

    /// Create a directory (with "." and ".." entries).
    pub fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        let (parent, name) = Self::split_parent(path);
        let parent_loc = self.parent_loc(&parent)?;
        if self.lookup(path).is_ok() {
            return Ok(());
        }
        let c = self.alloc_cluster()?;
        self.write_entry(
            parent_loc,
            &name,
            &Self::entry_bytes(&name, ATTR_DIRECTORY, c, 0),
        )?;
        let dot = Self::entry_bytes(b".          ", ATTR_DIRECTORY, c, 0);
        // ".." points at the parent, but 0 when the parent is the root dir
        let parent_ref = match parent_loc {
            DirLoc::Root => 0,
            DirLoc::Cluster(pc) => pc,
        };
        let dotdot = Self::entry_bytes(b"..         ", ATTR_DIRECTORY, parent_ref, 0);
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let mut buf = alloc::vec![0u8; ss * spc];
        buf[0..DIR_ENTRY_SIZE].copy_from_slice(&dot);
        buf[DIR_ENTRY_SIZE..2 * DIR_ENTRY_SIZE].copy_from_slice(&dotdot);
        self.write_sector_at(self.bpb.cluster_to_sector(c), &buf)
    }

    /// Delete a file (or empty dir): mark the entry deleted, free its chain.
    pub fn unlink(&mut self, path: &str) -> Result<(), Error> {
        let e = self.lookup(path)?;
        self.mark_deleted(path)?;
        let e: crate::fs::DirEntry = e.into();
        self.free_entry(&e)
    }

    /// Mark the dir entry of `path` deleted WITHOUT freeing its cluster
    /// chain (unlink-while-open: freed by `free_entry` on last close).
    pub fn mark_deleted(&mut self, path: &str) -> Result<(), Error> {
        let e = self.lookup(path)?;
        let (parent, name) = Self::split_parent(path);
        let dir = self.parent_loc(&parent)?;
        if e.is_dir()
            && !self
                .read_dir_loc(DirLoc::Cluster(e.first_cluster))?
                .is_empty()
        {
            return Err(Error::Io); // dir not empty
        }
        let slot = self.dir_slot(dir, &name)?;
        if !slot.exists {
            return Err(Error::NotFound);
        }
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(slot.sector, &mut buf)?;
        buf[slot.off] = DIR_DELETED;
        self.write_sector_at(slot.sector, &buf)
    }

    /// Free the cluster chain of an entry whose dir entry is already gone.
    pub fn free_entry(&mut self, entry: &crate::fs::DirEntry) -> Result<(), Error> {
        if entry.first_cluster >= 2 {
            self.free_chain(entry.first_cluster)?;
        }
        Ok(())
    }

    /// FAT16 has no FSInfo sector; flushing is just the device flush.
    pub fn flush(&mut self) -> Result<(), Error> {
        self.dev.flush()
    }
}

/// Generic FS ops over the path-based fat16 methods — the shape the kernel
/// bridge and the FUSE CLI consume.
impl<B: BlockDevice> crate::fs::FileSystem for Fat16<B> {
    fn lookup(&mut self, path: &str) -> Result<crate::fs::DirEntry, Error> {
        Ok(self.lookup(path)?.into())
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<crate::fs::DirEntry>, Error> {
        let loc = if path == "/" {
            DirLoc::Root
        } else {
            let e = self.lookup(path)?;
            if !e.is_dir() {
                return Err(Error::NotADirectory);
            }
            DirLoc::Cluster(e.first_cluster)
        };
        Ok(self
            .read_dir_loc(loc)?
            .into_iter()
            .map(Into::into)
            .collect())
    }
    fn read_file(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let e = self.lookup(path)?;
        self.read_file(&e, offset, buf)
    }
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize, Error> {
        self.write_at(path, offset, data)
    }
    fn create(&mut self, path: &str, attr: u8) -> Result<crate::fs::DirEntry, Error> {
        Ok(self.create(path, attr)?.into())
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
        if create {
            self.create(path, attr)?;
        }
        let e: crate::fs::DirEntry = self.lookup(path)?.into();
        let (parent, _) = Self::split_parent(path);
        Ok(crate::fs::FileHandle {
            name: e.name.clone(), // display name; to_short_name() re-derives 8.3
            entry: e,
            parent,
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
        if h.entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        self.read_entry(h.entry.first_cluster, h.entry.size, offset, buf)
    }
    fn write_handle(
        &mut self,
        h: &mut crate::fs::FileHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, Error> {
        if h.entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        let dir = self.parent_loc(&h.parent)?;
        let name = to_short_name(&h.name);
        let (done, first, size) =
            self.write_impl(dir, &name, &h.entry, offset, data, !h.deleted)?;
        h.entry.first_cluster = first;
        h.entry.size = size;
        Ok(done)
    }
    fn stat_handle(&mut self, h: &crate::fs::FileHandle) -> Result<crate::fs::DirEntry, Error> {
        Ok(h.entry.clone())
    }
    fn truncate_handle(&mut self, h: &mut crate::fs::FileHandle, size: u64) -> Result<(), Error> {
        let dir = self.parent_loc(&h.parent)?;
        let name = to_short_name(&h.name);
        let entry = h.entry.clone();
        // a handle unlinked while open has no live dir entry to update
        let (first, size) = self.truncate_impl(dir, &name, &entry, size, !h.deleted)?;
        h.entry.first_cluster = first;
        h.entry.size = size;
        Ok(())
    }
    fn close_handle(&mut self, h: crate::fs::FileHandle) -> Result<(), Error> {
        if h.deleted {
            self.free_entry(&h.entry)?; // deferred delete: free the chain now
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

const SECTOR: usize = 512;
const RESERVED_SECTORS: u16 = 1;
const NUM_FATS: u8 = 2;
const ROOT_ENTRIES: u16 = 512;
const MEDIA_FIXED: u8 = 0xF8;

struct Layout {
    spc: u8,
    fat_size: u16,
    total_sectors: u32,
}

fn le16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}
fn le32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// Pick sectors-per-cluster + FAT size so the volume lands in the FAT16
/// cluster-count range [4085, 65525).
fn layout(total_sectors: u32) -> Result<Layout, Error> {
    let root_dir_sectors = (ROOT_ENTRIES as u32 * DIR_ENTRY_SIZE as u32).div_ceil(SECTOR as u32);
    let fixed = RESERVED_SECTORS as u32 + root_dir_sectors;
    if total_sectors <= fixed {
        return Err(Error::NoSpace);
    }
    let tmp = total_sectors - fixed;
    for spc in [1u32, 2, 4, 8, 16, 32, 64, 128] {
        // closed form: FAT must hold cluster_count + 2 entries (0/1 reserved),
        // cluster_count = (tmp - NUM_FATS*fat_size)/spc, entries/sector = SECTOR/2
        // => fat_size >= (tmp + 2*spc) / ((SECTOR/2)*spc + NUM_FATS)
        let entries_per_sector = SECTOR as u32 / 2;
        let fat_size = (tmp + 2 * spc + entries_per_sector * spc + NUM_FATS as u32 - 1)
            / (entries_per_sector * spc + NUM_FATS as u32);
        let clusters = (tmp - NUM_FATS as u32 * fat_size) / spc;
        if (FAT16_MIN_CLUSTERS..crate::fat32::FAT32_MIN_CLUSTERS).contains(&clusters) {
            return Ok(Layout {
                spc: spc as u8,
                fat_size: fat_size as u16,
                total_sectors,
            });
        }
    }
    Err(Error::NoSpace) // too small or too large to be FAT16
}

fn boot_sector(l: &Layout, label: &[u8; 11]) -> [u8; SECTOR] {
    let mut b = [0u8; SECTOR];
    b[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]); // jump
    b[3..11].copy_from_slice(b"MOOSK   "); // OEM
    le16(&mut b, 11, SECTOR as u16);
    b[13] = l.spc;
    le16(&mut b, 14, RESERVED_SECTORS);
    b[16] = NUM_FATS;
    le16(&mut b, 17, ROOT_ENTRIES);
    if l.total_sectors < 0x1_0000 {
        le16(&mut b, 19, l.total_sectors as u16);
        le32(&mut b, 32, 0);
    } else {
        le16(&mut b, 19, 0); // 0 => use total32
        le32(&mut b, 32, l.total_sectors);
    }
    b[21] = MEDIA_FIXED;
    le16(&mut b, 22, l.fat_size);
    le16(&mut b, 24, 63); // sectors per track
    le16(&mut b, 26, 255); // heads
    le32(&mut b, 28, 0); // hidden
    b[36] = 0x80; // drive number
    b[38] = 0x29; // extended boot signature
    le32(&mut b, 39, 0x4D4F_4F53); // volume id "MOOS"
    b[43..54].copy_from_slice(label);
    b[54..62].copy_from_slice(FS_TYPE_FAT16);
    le16(&mut b, 510, BOOT_SIGNATURE);
    b
}

/// Format `dev` (capacity in 512-byte sectors) as an empty FAT16 volume.
pub fn mkfs<B: BlockDevice>(
    dev: &mut B,
    total_sectors: u32,
    label: &[u8; 11],
) -> Result<(), Error> {
    if dev.sector_size() != SECTOR as u32 {
        return Err(Error::UnsupportedSectorSize);
    }
    let l = layout(total_sectors)?;
    dev.write_sectors(0, &boot_sector(&l, label))?;

    // FAT sector 0 of every FAT: media descriptor + EOC.
    let mut fat0 = vec![0u8; SECTOR];
    le16(&mut fat0, 0, 0xFFF8);
    le16(&mut fat0, 2, 0xFFFF);
    for fat in 0..NUM_FATS {
        let base = RESERVED_SECTORS as u64 + fat as u64 * l.fat_size as u64;
        dev.write_sectors(base, &fat0)?;
    }
    // Zero the rest of the FAT area (no stale chain entries on reformat) and
    // the fixed root directory region so the volume reads as empty.
    let zero = vec![0u8; SECTOR];
    for fat in 0..NUM_FATS as u64 {
        let base = RESERVED_SECTORS as u64 + fat * l.fat_size as u64;
        for s in 1..l.fat_size as u64 {
            dev.write_sectors(base + s, &zero)?;
        }
    }
    let bpb = Bpb {
        bytes_per_sector: SECTOR as u16,
        sectors_per_cluster: l.spc,
        reserved_sectors: RESERVED_SECTORS,
        num_fats: NUM_FATS,
        root_entries: ROOT_ENTRIES,
        total_sectors: l.total_sectors,
        fat_size_16: l.fat_size,
    };
    let root_start = bpb.root_dir_start_sector() as u64;
    for s in 0..bpb.root_dir_sectors() as u64 {
        dev.write_sectors(root_start + s, &zero)?;
    }
    dev.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::MemDisk;
    use crate::fs::{self, FileSystem};

    const MIB32: u32 = 32 * 2048; // 32 MiB in 512-byte sectors

    fn mounted() -> Fat16<MemDisk> {
        let mut disk = MemDisk::new(MIB32 as u64, 512);
        mkfs(&mut disk, MIB32, b"NO NAME    ").unwrap();
        Fat16::mount(disk).unwrap()
    }

    #[test]
    fn parse_rejects_garbage() {
        let s = [0u8; 512];
        assert_eq!(Bpb::parse(&s), Err(Error::BadBootSignature));
    }

    /// A deleted entry must not hide a live one later in the same directory
    /// (both the fixed root region and cluster directories are scanned the
    /// same way), so the slot scan keeps the first free slot as a candidate.
    #[test]
    fn write_after_delete_in_same_dir() {
        let mut fs = mounted();
        fs.create("/A.TXT", crate::fs::ATTR_ARCHIVE).unwrap();
        fs.create("/B.TXT", crate::fs::ATTR_ARCHIVE).unwrap();
        fs.write_at("/A.TXT", 0, b"aa").unwrap();
        fs.write_at("/B.TXT", 0, b"bb").unwrap();
        fs.unlink("/A.TXT").unwrap();
        assert_eq!(fs.write_at("/B.TXT", 2, b"!").unwrap(), 1);
        let e = fs.lookup("/B.TXT").unwrap();
        assert_eq!(e.size, 3);
        fs.unlink("/B.TXT").unwrap();
        assert_eq!(fs.lookup("/B.TXT"), Err(Error::NotFound));
    }

    #[test]
    fn parse_accepts_mkfs_image() {
        let mut disk = MemDisk::new(MIB32 as u64, 512);
        mkfs(&mut disk, MIB32, b"NO NAME    ").unwrap();
        let mut img = vec![0u8; 512];
        disk.read_sectors(0, &mut img).unwrap();
        let bpb = Bpb::parse(&img).unwrap();
        assert_eq!(bpb.bytes_per_sector, 512);
        assert_eq!(bpb.root_entries, ROOT_ENTRIES);
        assert_eq!(bpb.root_dir_sectors(), 32);
        assert!(
            (FAT16_MIN_CLUSTERS..crate::fat32::FAT32_MIN_CLUSTERS).contains(&bpb.cluster_count())
        );
        // data region starts right after the fixed root dir region
        assert_eq!(bpb.cluster_to_sector(2), bpb.data_start_sector() as u64);
        // auto-detect classifies the image as FAT16
        let mut disk = MemDisk::new(MIB32 as u64, 512);
        mkfs(&mut disk, MIB32, b"NO NAME    ").unwrap();
        assert_eq!(fs::detect(&mut disk).unwrap(), fs::FsKind::Fat16);
    }

    #[test]
    fn parse_rejects_fat12_sized_volume() {
        // valid-looking FAT16 BPB but cluster count below 4085 => FAT12
        // (4096 sectors - 49 overhead = 4047 clusters)
        let mut s = boot_sector_with(4096, 1, 8, ROOT_ENTRIES);
        assert_eq!(Bpb::parse(&s), Err(Error::NotFat16));
        // fat_size_16 == 0 => FAT32, not ours
        s[22] = 0;
        s[23] = 0;
        assert_eq!(Bpb::parse(&s), Err(Error::NotFat16));
    }

    #[test]
    fn mount_and_root_is_empty() {
        let mut fs = mounted();
        let root = fs.read_dir_loc(DirLoc::Root).unwrap();
        assert!(root.is_empty());
        let e = fs.lookup("/").unwrap();
        assert!(e.is_dir());
        assert_eq!(fs.read_dir("/").unwrap().len(), 0);
    }

    #[test]
    fn lookup_missing_fails() {
        let mut fs = mounted();
        assert_eq!(fs.lookup("/NOPE.TXT"), Err(Error::NotFound));
    }

    #[test]
    fn write_then_read_roundtrip() {
        let mut fs = mounted();
        fs.create("/A.TXT", 0x20).unwrap();
        let data = b"hello fat16 write path";
        let n = fs.write_at("/A.TXT", 0, data).unwrap();
        assert_eq!(n, data.len());
        let e = fs.lookup("/a.txt").unwrap();
        assert_eq!(e.size as usize, data.len());
        let mut buf = vec![0u8; 64];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], data);
        // offset read
        let n = fs.read_file(&e, 6, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"fat16 write path");
        // persists across remount
        let disk = fs.into_inner();
        let mut fs2 = Fat16::mount(disk).unwrap();
        let e = fs2.lookup("/A.TXT").unwrap();
        let n = fs2.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], data);
    }

    #[test]
    fn write_spans_multiple_clusters() {
        let mut fs = mounted();
        fs.create("/BIG.BIN", 0x20).unwrap();
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        fs.write_at("/BIG.BIN", 0, &data).unwrap();
        // overwrite the middle (spc=1 at 32 MiB => 512-byte clusters)
        fs.write_at("/BIG.BIN", 2048, &[0xAA; 100]).unwrap();
        let e = fs.lookup("/BIG.BIN").unwrap();
        assert_eq!(e.size, 5000);
        let mut buf = vec![0u8; 5000];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(n, 5000);
        for (i, b) in buf.iter().enumerate() {
            let want = if (2048..2148).contains(&i) {
                0xAA
            } else {
                (i as u32 % 251) as u8
            };
            assert_eq!(*b, want, "mismatch at {i}");
        }
    }

    /// Shrink frees the tail clusters of the chain, grow zero-fills the gap
    /// (FAT16 has no FSInfo, so the FAT itself is the accounting).
    #[test]
    fn truncate_shrink_and_grow() {
        let mut fs = mounted();
        fs.create("/T.BIN", crate::fs::ATTR_ARCHIVE).unwrap();
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        fs.write_at("/T.BIN", 0, &data).unwrap();
        let mut h = fs.open("/T.BIN", false, 0).unwrap();
        fs.truncate_handle(&mut h, 100).unwrap();
        assert_eq!(h.entry.size, 100);
        assert_eq!(fs.lookup("/T.BIN").unwrap().size, 100);
        // one cluster left: the chain must end there
        assert_eq!(fs.chain(h.entry.first_cluster).unwrap().len(), 1);
        let mut buf = vec![0u8; 6000];
        let e = fs.lookup("/T.BIN").unwrap();
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(n, 100);
        assert_eq!(&buf[..100], &data[..100]);
        fs.truncate_handle(&mut h, 2500).unwrap();
        let e = fs.lookup("/T.BIN").unwrap();
        assert_eq!(e.size, 2500);
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(n, 2500);
        assert_eq!(&buf[..100], &data[..100]);
        assert!(
            buf[100..2500].iter().all(|b| *b == 0),
            "gap not zero-filled"
        );
        // truncate to 0 frees the chain and drops the first cluster
        let first = h.entry.first_cluster;
        fs.truncate_handle(&mut h, 0).unwrap();
        assert_eq!(h.entry.size, 0);
        assert_eq!(h.entry.first_cluster, 0);
        assert_eq!(fs.fat_entry(first).unwrap(), 0);
    }

    #[test]
    fn mkdir_nested_and_unlink() {
        let mut fs = mounted();
        fs.mkdir("/DIR").unwrap();
        fs.create("/DIR/B.TXT", 0x20).unwrap();
        fs.write_at("/DIR/B.TXT", 0, b"nested").unwrap();
        let e = fs.lookup("/dir/b.txt").unwrap();
        let mut buf = vec![0u8; 16];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"nested");
        // rm of non-empty dir fails, then works after unlink
        assert!(fs.unlink("/DIR").is_err());
        fs.unlink("/DIR/B.TXT").unwrap();
        assert_eq!(fs.lookup("/DIR/B.TXT"), Err(Error::NotFound));
        fs.unlink("/DIR").unwrap();
        assert!(fs.read_dir_loc(DirLoc::Root).unwrap().is_empty());
        fs.flush().unwrap();
    }

    /// Hand-write a valid FAT16 boot sector (512 B sectors) with the given
    /// geometry fields, for malformed-image tests.
    fn boot_sector_with(
        total_sectors: u32,
        spc: u8,
        fat_size: u16,
        root_entries: u16,
    ) -> [u8; 512] {
        let mut b = [0u8; 512];
        b[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
        le16(&mut b, 11, 512);
        b[13] = spc;
        le16(&mut b, 14, RESERVED_SECTORS);
        b[16] = NUM_FATS;
        le16(&mut b, 17, root_entries);
        if total_sectors < 0x1_0000 {
            le16(&mut b, 19, total_sectors as u16);
        } else {
            le16(&mut b, 19, 0);
            le32(&mut b, 32, total_sectors);
        }
        b[21] = MEDIA_FIXED;
        le16(&mut b, 22, fat_size);
        b[54..62].copy_from_slice(FS_TYPE_FAT16);
        le16(&mut b, 510, BOOT_SIGNATURE);
        b
    }

    #[test]
    fn parse_rejects_undersized_geometry_without_panic() {
        // total_sectors < reserved + fats*fat_size + root dir: would underflow
        let s = boot_sector_with(100, 1, 1000, ROOT_ENTRIES);
        assert_eq!(Bpb::parse(&s), Err(Error::Corrupt));
    }

    #[test]
    fn mount_rejects_bpb_larger_than_device() {
        let mut disk = MemDisk::new(1024, 512); // 512 KiB device
        let boot = boot_sector_with(MIB32, 1, 255, ROOT_ENTRIES); // claims 32 MiB
        disk.write_sectors(0, &boot).unwrap();
        assert!(matches!(Fat16::mount(disk), Err(Error::Corrupt)));
    }

    /// Point FAT[3] at `val` in both FATs of a fresh mkfs image.
    fn set_fat3(disk: &mut MemDisk, val: u16) {
        let mut s0 = vec![0u8; 512];
        disk.read_sectors(0, &mut s0).unwrap();
        let bpb = Bpb::parse(&s0).unwrap();
        let (sec, off) = bpb.fat_entry_loc(3);
        for fat in 0..bpb.num_fats as u64 {
            let s = bpb.fat_start_sector() as u64
                + fat * bpb.fat_size_16 as u64
                + (sec - bpb.fat_start_sector() as u64);
            let mut buf = vec![0u8; 512];
            disk.read_sectors(s, &mut buf).unwrap();
            buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
            disk.write_sectors(s, &buf).unwrap();
        }
    }

    #[test]
    fn chain_rejects_fat_loop_and_out_of_range() {
        let mut disk = MemDisk::new(MIB32 as u64, 512);
        mkfs(&mut disk, MIB32, b"NO NAME    ").unwrap();
        // self-loop: FAT[3] = 3 must terminate with Corrupt, not spin forever
        set_fat3(&mut disk, 3);
        let mut fs = Fat16::mount(disk).unwrap();
        assert_eq!(fs.chain(3), Err(Error::Corrupt));
        // out-of-range link (cluster 1 is reserved, not EOF)
        let mut disk = MemDisk::new(MIB32 as u64, 512);
        mkfs(&mut disk, MIB32, b"NO NAME    ").unwrap();
        set_fat3(&mut disk, 1);
        let mut fs = Fat16::mount(disk).unwrap();
        assert_eq!(fs.chain(3), Err(Error::Corrupt));
        // first cluster itself out of range
        assert_eq!(fs.chain(0xFFF0), Err(Error::Corrupt));
        // empty file (cluster 0) is an empty chain, not an error
        assert_eq!(fs.chain(0).unwrap(), Vec::<u32>::new());
    }

    #[test]
    fn root_dir_full_returns_nospace() {
        let mut fs = mounted();
        // the fixed root region holds exactly ROOT_ENTRIES entries
        for i in 0..ROOT_ENTRIES {
            let name = alloc::format!("/F{i:03}.TXT");
            fs.create(&name, 0x20).unwrap();
        }
        assert_eq!(fs.create("/ONE.TOO", 0x20).map(|_| ()), Err(Error::NoSpace));
        // a subdirectory chain still grows past its first cluster fine
        let mut fs = mounted();
        fs.mkdir("/D").unwrap();
        for i in 0..40u16 {
            let name = alloc::format!("/D/F{i:02}.TXT");
            fs.create(&name, 0x20).unwrap();
        }
        assert_eq!(fs.read_dir("/D").unwrap().len(), 40);
    }

    #[test]
    fn write_past_4gib_is_rejected() {
        let mut fs = mounted();
        fs.create("/A.TXT", 0x20).unwrap();
        assert_eq!(
            fs.write_at("/A.TXT", u64::MAX - 3, &[0u8; 8]),
            Err(Error::NoSpace)
        );
        assert_eq!(
            fs.write_at("/A.TXT", u32::MAX as u64, &[0u8; 1]),
            Err(Error::NoSpace)
        );
    }
}
