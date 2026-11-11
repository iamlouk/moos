//! Read-only FAT32 file system over a [`BlockDevice`].

use crate::block::BlockDevice;
use crate::fat32::bpb::{Bpb, CLUSTER_EOF_MIN};
use crate::Error;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub const ATTR_VOLUME_ID: u8 = 0x08;
pub const ATTR_DIRECTORY: u8 = 0x10;
pub const ATTR_LFN: u8 = 0x0F;

const DIR_ENTRY_SIZE: usize = 32;
const DIR_END: u8 = 0x00;
const DIR_DELETED: u8 = 0xE5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: [u8; 11],
    pub attr: u8,
    pub first_cluster: u32,
    pub size: u32,
}

impl DirEntry {
    pub fn is_dir(&self) -> bool {
        self.attr & ATTR_DIRECTORY != 0
    }
    /// 8.3 name as "NAME.EXT" (dot dropped for extensions-less names).
    pub fn display_name(&self) -> String {
        let base_end = self.name[..8].iter().position(|&c| c == b' ').unwrap_or(8);
        let ext_end = self.name[8..].iter().position(|&c| c == b' ').unwrap_or(3);
        let mut s = String::new();
        s.push_str(core::str::from_utf8(&self.name[..base_end]).unwrap_or("?"));
        if ext_end > 0 {
            s.push('.');
            s.push_str(core::str::from_utf8(&self.name[8..8 + ext_end]).unwrap_or("?"));
        }
        s
    }
}

pub struct Fat32<B: BlockDevice> {
    dev: B,
    bpb: Bpb,
}

impl<B: BlockDevice> Fat32<B> {
    pub fn mount(mut dev: B) -> Result<Self, Error> {
        let ss = dev.sector_size() as usize;
        let mut sector = alloc::vec![0u8; ss];
        dev.read_sectors(0, &mut sector)?;
        let bpb = Bpb::parse(&sector)?;
        if bpb.bytes_per_sector as usize != ss {
            return Err(Error::UnsupportedSectorSize);
        }
        Ok(Fat32 { dev, bpb })
    }

    pub fn bpb(&self) -> &Bpb {
        &self.bpb
    }

    fn read_at(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        if lba + buf.len() as u64 / ss > self.dev.num_sectors() {
            return Err(Error::Io);
        }
        self.dev.read_sectors(lba, buf)
    }

    /// FAT entry for `cluster` (masked to 28 bits).
    pub fn fat_entry(&mut self, cluster: u32) -> Result<u32, Error> {
        let (sector, off) = self.bpb.fat_entry_loc(cluster);
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        Ok(u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) & 0x0FFF_FFFF)
    }

    /// Cluster chain starting at `first`, terminating at EOF/bad (loop-guarded).
    pub fn chain(&mut self, first: u32) -> Result<Vec<u32>, Error> {
        let mut out = Vec::new();
        let mut c = first;
        let max = self.bpb.cluster_count() + 2;
        while (2..max).contains(&c) {
            out.push(c);
            let next = self.fat_entry(c)?;
            if next >= CLUSTER_EOF_MIN || next == 0x0FFF_FFF7 {
                break;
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

    /// All live entries of a directory cluster chain.
    pub fn read_dir(&mut self, dir_cluster: u32) -> Result<Vec<DirEntry>, Error> {
        let chain = self.chain(dir_cluster)?;
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let mut cluster_buf = alloc::vec![0u8; ss * spc];
        let mut out = Vec::new();
        'clusters: for c in chain {
            self.read_cluster(c, &mut cluster_buf)?;
            for chunk in cluster_buf.chunks(DIR_ENTRY_SIZE) {
                match chunk[0] {
                    DIR_END => break 'clusters,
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
        }
        Ok(out)
    }

    /// Look up `path` ("/" or "a/b/c", 8.3 names, case-insensitive-ish).
    pub fn lookup(&mut self, path: &str) -> Result<DirEntry, Error> {
        let mut cluster = self.bpb.root_cluster;
        let mut result = None;
        for comp in path.split('/').filter(|s| !s.is_empty()) {
            let entries = self.read_dir(cluster)?;
            let want = to_short_name(comp);
            let entry = entries
                .into_iter()
                .find(|e| e.name == want)
                .ok_or(Error::NotFound)?;
            if entry.is_dir() {
                cluster = entry.first_cluster;
            }
            result = Some(entry);
        }
        result.ok_or(Error::NotFound)
    }

    /// Read up to `buf.len()` bytes of a file at `offset`; returns bytes read.
    pub fn read_file(&mut self, entry: &DirEntry, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        if entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        let size = entry.size as u64;
        if offset >= size {
            return Ok(0);
        }
        let want = (size - offset).min(buf.len() as u64) as usize;
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let cluster_bytes = ss * spc;
        let mut done = 0usize;
        if entry.first_cluster >= 2 {
            for c in self.chain(entry.first_cluster)? {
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

    // ---- write path ----

    pub fn into_inner(self) -> B {
        self.dev
    }

    fn write_sector_at(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        if lba + buf.len() as u64 / ss > self.dev.num_sectors() {
            return Err(Error::Io);
        }
        self.dev.write_sectors(lba, buf)
    }

    /// Set a FAT entry (28 bits used, top nibble preserved), mirrored to all FATs.
    pub fn set_fat(&mut self, cluster: u32, val: u32) -> Result<(), Error> {
        let (sec, off) = self.bpb.fat_entry_loc(cluster);
        let ss = self.dev.sector_size() as usize;
        let fat0 = self.bpb.fat_start_sector() as u64;
        for fat in 0..self.bpb.num_fats as u64 {
            let s = fat0 + fat * self.bpb.fat_size_32 as u64 + (sec - fat0);
            let mut buf = alloc::vec![0u8; ss];
            self.read_at(s, &mut buf)?;
            let old = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
            let new = (old & 0xF000_0000) | (val & 0x0FFF_FFFF);
            buf[off..off + 4].copy_from_slice(&new.to_le_bytes());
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
                // zero the cluster so file tails read back as zeros
                let ss = self.dev.sector_size() as usize;
                let zero = alloc::vec![0u8; ss * self.bpb.sectors_per_cluster as usize];
                for s in 0..self.bpb.sectors_per_cluster as u64 {
                    self.write_sector_at(self.bpb.cluster_to_sector(c) + s, &zero)?;
                }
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
            self.set_fat(*chain.last().unwrap(), c)?;
            chain.push(c);
        }
        Ok(chain)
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
    /// Returns (cluster, byte offset in cluster).
    fn dir_slot(&mut self, dir_cluster: u32, name: &[u8; 11]) -> Result<(u64, usize, bool), Error> {
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let cb = ss * spc;
        let chain = self.chain(dir_cluster)?;
        for &c in &chain {
            let mut buf = alloc::vec![0u8; cb];
            self.read_cluster(c, &mut buf)?;
            for (i, chunk) in buf.chunks(DIR_ENTRY_SIZE).enumerate() {
                if chunk[0] == DIR_END || chunk[0] == DIR_DELETED {
                    return Ok((self.bpb.cluster_to_sector(c), i * DIR_ENTRY_SIZE, false));
                }
                if &chunk[0..11] == name {
                    return Ok((self.bpb.cluster_to_sector(c), i * DIR_ENTRY_SIZE, true));
                }
            }
        }
        // no free slot: extend the directory by one cluster
        let c = self.alloc_cluster()?;
        self.set_fat(*chain.last().unwrap(), c)?;
        Ok((self.bpb.cluster_to_sector(c), 0, false))
    }

    fn write_entry(&mut self, dir_cluster: u32, name: &[u8; 11], entry: &[u8; DIR_ENTRY_SIZE]) -> Result<(), Error> {
        let (sector, off, exists) = self.dir_slot(dir_cluster, name)?;
        if exists {
            return Err(Error::Io); // caller must check existence first
        }
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        buf[off..off + DIR_ENTRY_SIZE].copy_from_slice(entry);
        self.write_sector_at(sector, &buf)
    }

    /// Update cluster/size of an existing dir entry (in its parent dir).
    fn update_entry(&mut self, dir_cluster: u32, name: &[u8; 11], cluster: u32, size: u32) -> Result<(), Error> {
        let (sector, off, exists) = self.dir_slot(dir_cluster, name)?;
        if !exists {
            return Err(Error::NotFound);
        }
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        buf[off + 20..off + 22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        buf[off + 26..off + 28].copy_from_slice(&(cluster as u16).to_le_bytes());
        buf[off + 28..off + 32].copy_from_slice(&size.to_le_bytes());
        self.write_sector_at(sector, &buf)
    }

    /// Split "/a/b/c" into (parent dir path, short name).
    fn split_parent(path: &str) -> (String, [u8; 11]) {
        let trimmed = path.trim_matches('/');
        let (parent, name) = match trimmed.rfind('/') {
            Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
            None => ("", trimmed),
        };
        let parent = if parent.is_empty() { "/".to_string() } else { format!("/{parent}") };
        (parent, to_short_name(name))
    }

    fn parent_cluster(&mut self, parent_path: &str) -> Result<u32, Error> {
        if parent_path == "/" {
            Ok(self.bpb.root_cluster)
        } else {
            let e = self.lookup(parent_path)?;
            if !e.is_dir() {
                return Err(Error::NotADirectory);
            }
            Ok(e.first_cluster)
        }
    }

    /// Create a file/dir entry (no cluster yet); returns the existing entry if present.
    pub fn create(&mut self, path: &str, attr: u8) -> Result<DirEntry, Error> {
        let (parent, name) = Self::split_parent(path);
        if let Ok(e) = self.lookup(path) {
            return Ok(e);
        }
        let dir = self.parent_cluster(&parent)?;
        let entry = DirEntry { name, attr, first_cluster: 0, size: 0 };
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
        let dir = self.parent_cluster(&parent)?;
        let mut first = e.first_cluster;
        if first < 2 {
            first = self.alloc_cluster()?;
            self.update_entry(dir, &name, first, 0)?;
        }
        let needed = offset + data.len() as u64;
        let chain = self.ensure_chain(first, needed)?;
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
        if needed > e.size as u64 {
            self.update_entry(dir, &name, first, needed as u32)?;
        }
        Ok(done)
    }

    /// Create a directory (with "." and ".." entries).
    pub fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        let (parent, name) = Self::split_parent(path);
        let parent_cluster = self.parent_cluster(&parent)?;
        if self.lookup(path).is_ok() {
            return Ok(());
        }
        let c = self.alloc_cluster()?;
        self.write_entry(parent_cluster, &name, &Self::entry_bytes(&name, ATTR_DIRECTORY, c, 0))?;
        let dot = Self::entry_bytes(b".          ", ATTR_DIRECTORY, c, 0);
        // ".." points at the parent, but 0 when the parent is the root dir
        let parent_ref = if parent_cluster == self.bpb.root_cluster { 0 } else { parent_cluster };
        let dotdot = Self::entry_bytes(b"..         ", ATTR_DIRECTORY, parent_ref, 0);
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let mut buf = alloc::vec![0u8; ss * spc];
        buf[0..DIR_ENTRY_SIZE].copy_from_slice(&dot);
        buf[DIR_ENTRY_SIZE..2 * DIR_ENTRY_SIZE].copy_from_slice(&dotdot);
        self.write_sector_at(self.bpb.cluster_to_sector(c), &buf)
    }

    /// Delete a file (or empty dir): free its chain, mark the entry deleted.
    pub fn unlink(&mut self, path: &str) -> Result<(), Error> {
        let e = self.lookup(path)?;
        let (parent, name) = Self::split_parent(path);
        let dir = self.parent_cluster(&parent)?;
        if e.is_dir() && !self.read_dir(e.first_cluster)?.is_empty() {
            return Err(Error::Io); // dir not empty
        }
        if e.first_cluster >= 2 {
            self.free_chain(e.first_cluster)?;
        }
        let (sector, off, exists) = self.dir_slot(dir, &name)?;
        if !exists {
            return Err(Error::NotFound);
        }
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        buf[off] = DIR_DELETED;
        self.write_sector_at(sector, &buf)
    }

    /// Rewrite the FSInfo free-cluster count and flush the device.
    pub fn flush(&mut self) -> Result<(), Error> {
        let max = self.bpb.cluster_count() + 2;
        let mut free = 0u32;
        for c in 2..max {
            if self.fat_entry(c)? == 0 {
                free += 1;
            }
        }
        let ss = self.dev.sector_size() as usize;
        let mut info = alloc::vec![0u8; ss];
        self.read_at(self.bpb.fs_info_sector as u64, &mut info)?;
        info[488..492].copy_from_slice(&free.to_le_bytes());
        info[492..496].copy_from_slice(&2u32.to_le_bytes());
        self.write_sector_at(self.bpb.fs_info_sector as u64, &info)?;
        self.dev.flush()
    }
}

impl From<DirEntry> for crate::fs::DirEntry {
    fn from(e: DirEntry) -> Self {
        crate::fs::DirEntry {
            name: e.display_name(),
            attr: e.attr,
            first_cluster: e.first_cluster,
            size: e.size as u64,
        }
    }
}

/// Generic FS ops over the path-based fat32 methods — this is the shape the
/// kernel bridge and the FUSE CLI consume; ext2 will implement the same trait.
impl<B: BlockDevice> crate::fs::FileSystem for Fat32<B> {
    fn lookup(&mut self, path: &str) -> Result<crate::fs::DirEntry, Error> {
        Ok(self.lookup(path)?.into())
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<crate::fs::DirEntry>, Error> {
        let cluster = if path == "/" {
            self.bpb.root_cluster
        } else {
            self.lookup(path)?.first_cluster
        };
        Ok(self.read_dir(cluster)?.into_iter().map(Into::into).collect())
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
}

/// Convert a display name to an 8.3 short name (uppercased, space-padded).
pub fn to_short_name(name: &str) -> [u8; 11] {
    let mut out = [b' '; 11];
    let upper: Vec<u8> = name.bytes().map(|b| b.to_ascii_uppercase()).collect();
    let (base, ext) = match upper.iter().position(|&b| b == b'.') {
        Some(dot) => (&upper[..dot], &upper[dot + 1..]),
        None => (&upper[..], &[][..]),
    };
    let base = &base[..base.len().min(8)];
    let ext = &ext[..ext.len().min(3)];
    out[..base.len()].copy_from_slice(base);
    out[8..8 + ext.len()].copy_from_slice(ext);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::MemDisk;
    use crate::fat32::mkfs;

    fn mounted() -> Fat32<MemDisk> {
        let mut disk = MemDisk::new(64 * 2048, 512);
        mkfs::mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        Fat32::mount(disk).unwrap()
    }

    #[test]
    fn mount_and_root_is_empty() {
        let mut fs = mounted();
        let root = fs.read_dir(fs.bpb().root_cluster).unwrap();
        assert!(root.is_empty());
    }

    #[test]
    fn lookup_missing_fails() {
        let mut fs = mounted();
        assert_eq!(fs.lookup("/NOPE.TXT"), Err(Error::NotFound));
    }

    #[test]
    fn short_name_roundtrip() {
        assert_eq!(&to_short_name("hello.txt"), b"HELLO   TXT");
        assert_eq!(&to_short_name("A"), b"A          ");
    }

    /// Hand-write a HELLO.TXT into a fresh image, then read it through the FS.
    #[test]
    fn read_file_roundtrip() {
        use crate::fat32::bpb::Bpb;
        let mut disk = MemDisk::new(64 * 2048, 512);
        mkfs::mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        let mut s0 = vec![0u8; 512];
        disk.read_sectors(0, &mut s0).unwrap();
        let bpb = Bpb::parse(&s0).unwrap();

        let content = b"Hello, FAT32!\n";
        // data in cluster 3
        let mut data = vec![0u8; 512];
        data[..content.len()].copy_from_slice(content);
        disk.write_sectors(bpb.cluster_to_sector(3), &data).unwrap();
        // FAT[3] = EOF in both FATs
        let (fat_sec, fat_off) = bpb.fat_entry_loc(3);
        for fat in 0..bpb.num_fats as u64 {
            let mut s = vec![0u8; 512];
            disk.read_sectors(bpb.fat_start_sector() as u64 + fat * bpb.fat_size_32 as u64 + (fat_sec - bpb.fat_start_sector() as u64), &mut s).unwrap();
            let _ = fat_sec;
            let off = fat_off;
            s[off..off + 4].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
            disk.write_sectors(bpb.fat_start_sector() as u64 + fat * bpb.fat_size_32 as u64 + (fat_sec - bpb.fat_start_sector() as u64), &s).unwrap();
        }
        // root dir entry for HELLO.TXT in cluster 2
        let mut dir = vec![0u8; 512];
        dir[0..11].copy_from_slice(b"HELLO   TXT");
        dir[11] = 0x20; // archive
        dir[20..22].copy_from_slice(&0u16.to_le_bytes()); // cluster hi
        dir[26..28].copy_from_slice(&3u16.to_le_bytes()); // cluster lo
        dir[28..32].copy_from_slice(&(content.len() as u32).to_le_bytes());
        disk.write_sectors(bpb.cluster_to_sector(2), &dir).unwrap();

        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.read_dir(fs.bpb().root_cluster).unwrap();
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].display_name(), "HELLO.TXT");
        let e = fs.lookup("/hello.txt").unwrap();
        let mut buf = vec![0u8; 64];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], content);
        // offset read
        let n = fs.read_file(&e, 7, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"FAT32!\n");
    }

    #[test]
    fn write_then_read_roundtrip() {
        let mut fs = mounted();
        fs.create("/A.TXT", 0x20).unwrap();
        let data = b"hello fat32 write path";
        let n = fs.write_at("/A.TXT", 0, data).unwrap();
        assert_eq!(n, data.len());
        let e = fs.lookup("/a.txt").unwrap();
        assert_eq!(e.size as usize, data.len());
        let mut buf = vec![0u8; 64];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], data);
        // persists across remount
        let disk = fs.into_inner();
        let mut fs2 = Fat32::mount(disk).unwrap();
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
        // overwrite the middle
        fs.write_at("/BIG.BIN", 2048, &[0xAA; 100]).unwrap();
        let e = fs.lookup("/BIG.BIN").unwrap();
        assert_eq!(e.size, 5000);
        let mut buf = vec![0u8; 5000];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(n, 5000);
        for (i, b) in buf.iter().enumerate() {
            let want = if (2048..2148).contains(&i) { 0xAA } else { (i as u32 % 251) as u8 };
            assert_eq!(*b, want, "mismatch at {i}");
        }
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
        assert!(fs.read_dir(fs.bpb().root_cluster).unwrap().is_empty());
        fs.flush().unwrap();
    }
}


