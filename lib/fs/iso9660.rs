//! ISO9660 (ECMA-119) read-only driver — one FS in the generic moos-fs crate.
//! Parses the primary volume descriptor (PVD at byte 32768), walks the root
//! directory record's extent and each directory extent's records. Rock Ridge
//! / Joliet extensions are not interpreted (plain ISO names, compared ASCII
//! case-insensitively). Writes are rejected with Error::ReadOnly.
//! `mkfs` below builds minimal spec-conformant images (system area, PVD,
//! L+M path tables, terminator) for fixtures/tests.

use crate::block::BlockDevice;
use crate::fs::{le_u32, ATTR_DIRECTORY};
use crate::Error;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Logical block size of volume descriptors / directory extents.
pub const LOGICAL_BLOCK_SIZE: usize = 2048;
/// First volume descriptor block (the system area is blocks 0..16).
pub const PVD_BLOCK: u32 = 16;
/// Byte offset of the PVD: block 16 * 2048.
pub const PVD_BYTE_OFFSET: usize = PVD_BLOCK as usize * LOGICAL_BLOCK_SIZE;

const VD_TYPE_PVD: u8 = 1;
const VD_TYPE_TERMINATOR: u8 = 255;
const STD_ID: &[u8; 5] = b"CD001";
const VD_VERSION: u8 = 1;

// PVD field offsets (ECMA-119 8.4)
const PVD_SYSTEM_ID: usize = 8;
const PVD_VOLUME_ID: usize = 40;
const PVD_VOLUME_SPACE_SIZE: usize = 80; // both-endian u32
const PVD_VOLUME_SET_SIZE: usize = 120;
const PVD_VOLUME_SEQ: usize = 124;
const PVD_LOGICAL_BLOCK_SIZE: usize = 128;
const PVD_PATH_TABLE_SIZE: usize = 132; // both-endian u32
const PVD_L_PATH_TABLE: usize = 140; // LE u32
const PVD_M_PATH_TABLE: usize = 148; // BE u32
const PVD_ROOT_RECORD: usize = 156; // fixed 34-byte directory record
const PVD_APP_ID: usize = 286;
const PVD_CREATE_TIME: usize = 429;
const PVD_MOD_TIME: usize = 446;
const PVD_EXPIRE_TIME: usize = 463;
const PVD_EFFECTIVE_TIME: usize = 480;

// directory record field offsets (ECMA-119 9.1)
const DR_EXTENT: usize = 2; // both-endian u32
const DR_DATA_LENGTH: usize = 10; // both-endian u32
const DR_FLAGS: usize = 25;
const DR_LEN_FI: usize = 32;
const DR_IDENT: usize = 33;
const DR_FIXED: usize = 34;

const FLAG_HIDDEN: u8 = 0x01;
const FLAG_DIRECTORY: u8 = 0x02;
/// Identifier byte of the "." (self) record in every directory extent.
const ID_SELF: u8 = 0;
/// Identifier byte of the ".." (parent) record.
const ID_PARENT: u8 = 1;
/// Version suffix appended to file identifiers (";1").
const VERSION_SUFFIX: u8 = b';';

const MAX_BLOCK_SIZE: usize = 64 * 1024;

fn be_u32(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn put_both_u16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
    b[off + 2..off + 4].copy_from_slice(&v.to_be_bytes());
}

fn put_both_u32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    b[off + 4..off + 8].copy_from_slice(&v.to_be_bytes());
}

/// Fixed recording timestamp (2026-12-16 00:00:00 GMT) so generated images
/// are byte-for-byte deterministic: 7-byte binary form.
const RECORDING_TIME: [u8; 7] = [126, 12, 16, 0, 0, 0, 0]; // 2026-12-16, years since 1900
/// Same instant as a 17-byte decimal datetime + GMT offset byte.
const DEC_TIME: &[u8; 17] = b"2026121600000000\x00";

/// One parsed directory record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirRecord {
    /// Extent (logical block number) holding the file data / child records.
    pub extent: u32,
    /// Data length in bytes (extent size for directories).
    pub size: u32,
    pub flags: u8,
    /// File identifier with any ";version" suffix stripped ("" for ./..).
    pub name: String,
}

impl DirRecord {
    fn parse(b: &[u8]) -> Result<DirRecord, Error> {
        let len = b[0] as usize;
        if len < DR_FIXED || b.len() < len {
            return Err(Error::Corrupt);
        }
        let r = &b[..len];
        let len_fi = r[DR_LEN_FI] as usize;
        if DR_IDENT + len_fi > len {
            return Err(Error::Corrupt);
        }
        let raw = &r[DR_IDENT..DR_IDENT + len_fi];
        let name = match raw {
            [ID_SELF] | [ID_PARENT] => String::new(),
            _ => {
                let end = raw
                    .iter()
                    .position(|&c| c == VERSION_SUFFIX)
                    .unwrap_or(raw.len());
                String::from_utf8_lossy(&raw[..end]).into_owned()
            }
        };
        Ok(DirRecord {
            extent: le_u32(r, DR_EXTENT),
            size: le_u32(r, DR_DATA_LENGTH),
            flags: r[DR_FLAGS],
            name,
        })
    }

    pub fn is_dir(&self) -> bool {
        self.flags & FLAG_DIRECTORY != 0
    }

    fn is_self_or_parent(&self) -> bool {
        self.name.is_empty()
    }
}

/// Parsed primary volume descriptor (only the fields the driver needs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pvd {
    pub volume_blocks: u32,
    pub block_size: u32,
    pub path_table_size: u32,
    pub l_path_table: u32,
    pub m_path_table: u32,
    pub root: DirRecord,
}

impl Pvd {
    fn parse(b: &[u8]) -> Result<Pvd, Error> {
        if b.len() < PVD_ROOT_RECORD + DR_FIXED
            || b[0] != VD_TYPE_PVD
            || &b[1..6] != STD_ID
            || b[6] != VD_VERSION
        {
            return Err(Error::NotIso9660);
        }
        let block_size = le_u32(b, PVD_LOGICAL_BLOCK_SIZE);
        if block_size == 0 || !block_size.is_power_of_two() || block_size as usize > MAX_BLOCK_SIZE
        {
            return Err(Error::NotIso9660);
        }
        Ok(Pvd {
            volume_blocks: le_u32(b, PVD_VOLUME_SPACE_SIZE),
            block_size,
            path_table_size: le_u32(b, PVD_PATH_TABLE_SIZE),
            l_path_table: le_u32(b, PVD_L_PATH_TABLE),
            m_path_table: be_u32(b, PVD_M_PATH_TABLE),
            root: DirRecord::parse(&b[PVD_ROOT_RECORD..])?,
        })
    }
}

fn entry_of(r: &DirRecord, name: &str) -> crate::fs::DirEntry {
    crate::fs::DirEntry {
        name: name.to_string(),
        attr: if r.is_dir() { ATTR_DIRECTORY } else { 0 },
        first_cluster: r.extent,
        size: r.size as u64,
    }
}

pub struct Iso9660<B: BlockDevice> {
    dev: B,
    block_size: usize,
    volume_blocks: u32,
    root: DirRecord,
}

impl<B: BlockDevice> Iso9660<B> {
    pub fn mount(mut dev: B) -> Result<Self, Error> {
        let ss = dev.sector_size() as usize;
        if ss == 0 || !ss.is_power_of_two() || !PVD_BYTE_OFFSET.is_multiple_of(ss) {
            return Err(Error::UnsupportedSectorSize);
        }
        let lba = (PVD_BYTE_OFFSET / ss) as u64;
        let mut buf = alloc::vec![0u8; ss];
        dev.read_sectors(lba, &mut buf)?;
        let pvd = Pvd::parse(&buf[PVD_BYTE_OFFSET - lba as usize * ss..])?;
        let block_size = pvd.block_size as usize;
        if !block_size.is_multiple_of(ss) || pvd.volume_blocks == 0 {
            return Err(Error::UnsupportedSectorSize);
        }
        if !pvd.root.is_dir() {
            return Err(Error::Corrupt);
        }
        let fs = Iso9660 {
            dev,
            block_size,
            volume_blocks: pvd.volume_blocks,
            root: pvd.root.clone(),
        };
        fs.check_extent(&fs.root)?;
        Ok(fs)
    }

    pub fn into_inner(self) -> B {
        self.dev
    }

    /// An extent must lie inside the volume (garbage PVD/dir records => Corrupt).
    fn check_extent(&self, r: &DirRecord) -> Result<(), Error> {
        let blocks = (r.size as u64).div_ceil(self.block_size as u64);
        if r.size == 0 || r.extent as u64 + blocks > self.volume_blocks as u64 {
            return Err(Error::Corrupt);
        }
        Ok(())
    }

    /// Read `buf` at an absolute byte offset (unaligned offsets handled by
    /// reading whole sectors into a scratch buffer).
    fn read_bytes(&mut self, mut byte_off: u64, mut buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        let mut sec = alloc::vec![0u8; ss as usize];
        while !buf.is_empty() {
            let lba = byte_off / ss;
            if lba >= self.dev.num_sectors() {
                return Err(Error::Io);
            }
            let in_sec = (byte_off % ss) as usize;
            let n = ((ss as usize) - in_sec).min(buf.len());
            self.dev.read_sectors(lba, &mut sec)?;
            let (head, tail) = buf.split_at_mut(n);
            head.copy_from_slice(&sec[in_sec..in_sec + n]);
            buf = tail;
            byte_off += n as u64;
        }
        Ok(())
    }

    /// Live records of a directory extent ("." / ".." and hidden entries
    /// skipped). Records never cross a logical block boundary; a zero length
    /// byte pads to the next one.
    pub fn read_dir_records(&mut self, dir: &DirRecord) -> Result<Vec<DirRecord>, Error> {
        if !dir.is_dir() {
            return Err(Error::NotADirectory);
        }
        self.check_extent(dir)?;
        let bs = self.block_size;
        let nblocks = (dir.size as usize).div_ceil(bs);
        let mut buf = alloc::vec![0u8; nblocks * bs];
        self.read_bytes(dir.extent as u64 * bs as u64, &mut buf)?;
        let mut out = Vec::new();
        let mut off = 0usize;
        while off < dir.size as usize {
            let len = buf[off] as usize;
            if len == 0 {
                off = (off / bs + 1) * bs;
                continue;
            }
            if off + len > buf.len() || off + len > (off / bs + 1) * bs {
                return Err(Error::Corrupt);
            }
            let rec = DirRecord::parse(&buf[off..])?;
            if !rec.is_self_or_parent() && rec.flags & FLAG_HIDDEN == 0 {
                out.push(rec);
            }
            off += len;
        }
        Ok(out)
    }

    /// Resolve `path` ("/" = root) component by component; ISO names compare
    /// ASCII case-insensitively (d-characters are uppercase-only by spec).
    pub fn lookup_record(&mut self, path: &str) -> Result<DirRecord, Error> {
        let mut cur = self.root.clone();
        for comp in path.split('/').filter(|s| !s.is_empty()) {
            if !cur.is_dir() {
                return Err(Error::NotADirectory);
            }
            cur = self
                .read_dir_records(&cur)?
                .into_iter()
                .find(|e| e.name.eq_ignore_ascii_case(comp))
                .ok_or(Error::NotFound)?;
        }
        Ok(cur)
    }

    fn read_record_data(
        &mut self,
        r: &DirRecord,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        if r.is_dir() {
            return Err(Error::IsADirectory);
        }
        let size = r.size as u64;
        if offset >= size {
            return Ok(0);
        }
        self.check_extent(r)?;
        let n = (buf.len() as u64).min(size - offset) as usize;
        self.read_bytes(
            r.extent as u64 * self.block_size as u64 + offset,
            &mut buf[..n],
        )?;
        Ok(n)
    }
}

/// Split "/a/b/c" into (parent path, name); "/" => ("/", "/").
fn split_parent(path: &str) -> (String, String) {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return ("/".to_string(), "/".to_string());
    }
    match trimmed.rfind('/') {
        Some(i) => (format!("/{}", &trimmed[..i]), trimmed[i + 1..].to_string()),
        None => ("/".to_string(), trimmed.to_string()),
    }
}

impl<B: BlockDevice> crate::fs::FileSystem for Iso9660<B> {
    fn lookup(&mut self, path: &str) -> Result<crate::fs::DirEntry, Error> {
        let rec = self.lookup_record(path)?;
        let (_, name) = split_parent(path);
        Ok(entry_of(&rec, &name))
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<crate::fs::DirEntry>, Error> {
        let rec = self.lookup_record(path)?;
        let records = self.read_dir_records(&rec)?;
        Ok(records.iter().map(|r| entry_of(r, &r.name)).collect())
    }
    fn read_file(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let rec = self.lookup_record(path)?;
        self.read_record_data(&rec, offset, buf)
    }
    fn write_at(&mut self, _path: &str, _offset: u64, _data: &[u8]) -> Result<usize, Error> {
        Err(Error::ReadOnly)
    }
    fn create(&mut self, _path: &str, _attr: u8) -> Result<crate::fs::DirEntry, Error> {
        Err(Error::ReadOnly)
    }
    fn mkdir(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    fn unlink(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    fn flush(&mut self) -> Result<(), Error> {
        Ok(()) // nothing was ever written
    }
    fn open(
        &mut self,
        path: &str,
        create: bool,
        _attr: u8,
    ) -> Result<crate::fs::FileHandle, Error> {
        if create {
            return Err(Error::ReadOnly);
        }
        let rec = self.lookup_record(path)?;
        let (parent, name) = split_parent(path);
        Ok(crate::fs::FileHandle {
            entry: entry_of(&rec, &name),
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
        let rec = DirRecord {
            extent: h.entry.first_cluster,
            size: h.entry.size as u32,
            flags: if h.entry.is_dir() { FLAG_DIRECTORY } else { 0 },
            name: h.name.clone(),
        };
        self.read_record_data(&rec, offset, buf)
    }
    fn write_handle(
        &mut self,
        _h: &mut crate::fs::FileHandle,
        _offset: u64,
        _data: &[u8],
    ) -> Result<usize, Error> {
        Err(Error::ReadOnly)
    }
    fn stat_handle(&mut self, h: &crate::fs::FileHandle) -> Result<crate::fs::DirEntry, Error> {
        Ok(h.entry.clone())
    }
    fn truncate_handle(&mut self, _h: &mut crate::fs::FileHandle, _size: u64) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    fn close_handle(&mut self, _h: crate::fs::FileHandle) -> Result<(), Error> {
        Ok(())
    }
    fn mark_deleted(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    fn free_entry(&mut self, _entry: &crate::fs::DirEntry) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
}

// ---------------------------------------------------------------------------
// Image writer (fixture/test generation; the driver itself is read-only)
// ---------------------------------------------------------------------------

/// One file to place in a generated image; `path` is '/'-separated, each
/// component is uppercased into a d-character identifier.
pub struct MkEntry<'a> {
    pub path: &'a str,
    pub data: &'a [u8],
}

struct Node {
    name: String,
    is_dir: bool,
    data: Vec<u8>,
    children: Vec<Node>,
    extent: u32,
    size: u32,
    dir_no: u16,
}

fn upper(s: &str) -> String {
    s.chars().map(|c| c.to_ascii_uppercase()).collect()
}

fn build_tree(files: &[MkEntry]) -> Result<Node, Error> {
    let mut root = Node {
        name: String::new(),
        is_dir: true,
        data: Vec::new(),
        children: Vec::new(),
        extent: 0,
        size: 0,
        dir_no: 0,
    };
    let mut sorted: Vec<&MkEntry> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(b.path));
    for f in sorted {
        let comps: Vec<String> = f
            .path
            .split('/')
            .filter(|s| !s.is_empty())
            .map(upper)
            .collect();
        if comps.is_empty() {
            return Err(Error::Unsupported);
        }
        insert_rec(&mut root, &comps, f.data)?;
    }
    Ok(root)
}

fn insert_rec(node: &mut Node, comps: &[String], data: &[u8]) -> Result<(), Error> {
    let name = &comps[0];
    if comps.len() == 1 {
        if node.children.iter().any(|c| &c.name == name) {
            return Err(Error::Unsupported); // duplicate name
        }
        node.children.push(Node {
            name: name.clone(),
            is_dir: false,
            data: data.to_vec(),
            children: Vec::new(),
            extent: 0,
            size: 0,
            dir_no: 0,
        });
        return Ok(());
    }
    let idx = match node
        .children
        .iter()
        .position(|c| c.is_dir && &c.name == name)
    {
        Some(i) => i,
        None => {
            node.children.push(Node {
                name: name.clone(),
                is_dir: true,
                data: Vec::new(),
                children: Vec::new(),
                extent: 0,
                size: 0,
                dir_no: 0,
            });
            node.children.len() - 1
        }
    };
    insert_rec(&mut node.children[idx], &comps[1..], data)
}

/// Record length for an identifier of `len_fi` bytes (padded to even).
fn rec_len(len_fi: usize) -> usize {
    let len = DR_FIXED + len_fi;
    if len.is_multiple_of(2) {
        len
    } else {
        len + 1
    }
}

/// Serialize one directory record at `b[off..]` (padded to an even length).
fn put_record(b: &mut [u8], off: usize, extent: u32, size: u32, flags: u8, ident: &[u8]) {
    let len = rec_len(ident.len());
    b[off] = len as u8;
    b[off + 1] = 0; // no extended attributes
    put_both_u32(b, off + DR_EXTENT, extent);
    put_both_u32(b, off + DR_DATA_LENGTH, size);
    b[off + 18..off + 25].copy_from_slice(&RECORDING_TIME);
    b[off + DR_FLAGS] = flags;
    b[off + 26] = 0; // file unit size (no interleave)
    b[off + 27] = 0; // interleave gap
    put_both_u16(b, off + 28, 1); // volume sequence number
    b[off + DR_LEN_FI] = ident.len() as u8;
    b[off + DR_IDENT..off + DR_IDENT + ident.len()].copy_from_slice(ident);
}

/// Pad to the next logical block when a record of `len` bytes would cross a
/// block boundary; returns the record's start offset and advances past it.
fn place_record(off: &mut usize, len: usize) -> usize {
    if *off % LOGICAL_BLOCK_SIZE + len > LOGICAL_BLOCK_SIZE {
        *off += LOGICAL_BLOCK_SIZE - *off % LOGICAL_BLOCK_SIZE;
    }
    let start = *off;
    *off += len;
    start
}

/// Number of logical blocks the directory's records occupy when packed
/// (the tail of the last block is zero padding).
fn dir_extent_blocks(node: &Node) -> usize {
    let mut off = 0usize;
    place_record(&mut off, rec_len(1)); // self
    place_record(&mut off, rec_len(1)); // parent
    for c in &node.children {
        let len_fi = if c.is_dir {
            c.name.len()
        } else {
            c.name.len() + 2 // ";1" version suffix
        };
        place_record(&mut off, rec_len(len_fi));
    }
    off.div_ceil(LOGICAL_BLOCK_SIZE)
}

/// Assign extents + sizes: directories first (pre-order, root = dir no. 1),
/// then file data. Returns the first free block.
fn assign_layout(root: &mut Node, first_data_block: u32) -> u32 {
    let mut next = first_data_block;
    fn layout_dir(node: &mut Node, next: &mut u32, dir_no: &mut u16) {
        node.dir_no = *dir_no;
        *dir_no += 1;
        let blocks = dir_extent_blocks(node);
        node.extent = *next;
        node.size = (blocks * LOGICAL_BLOCK_SIZE) as u32;
        *next += blocks as u32;
        for c in &mut node.children {
            if c.is_dir {
                layout_dir(c, next, dir_no);
            }
        }
    }
    let mut dir_no = 1u16;
    layout_dir(root, &mut next, &mut dir_no);
    fn layout_files(node: &mut Node, next: &mut u32) {
        for c in &mut node.children {
            if c.is_dir {
                layout_files(c, next);
            } else {
                let blocks = (c.data.len() as u64).div_ceil(LOGICAL_BLOCK_SIZE as u64) as u32;
                c.extent = *next;
                c.size = c.data.len() as u32;
                *next += blocks.max(1);
            }
        }
    }
    layout_files(root, &mut next);
    next
}

/// Path table records (pre-order, root = dir no. 1); `big_endian` selects the
/// M path table encoding.
fn path_table(node: &Node, big_endian: bool) -> Vec<u8> {
    let mut out = Vec::new();
    fn walk(node: &Node, parent_no: u16, out: &mut Vec<u8>, big_endian: bool) {
        let ident: &[u8] = if node.name.is_empty() {
            &[ID_SELF]
        } else {
            node.name.as_bytes()
        };
        let len_di = ident.len();
        out.push(len_di as u8);
        out.push(0); // ext attr len
        if big_endian {
            out.extend_from_slice(&node.extent.to_be_bytes());
            out.extend_from_slice(&parent_no.to_be_bytes());
        } else {
            out.extend_from_slice(&node.extent.to_le_bytes());
            out.extend_from_slice(&parent_no.to_le_bytes());
        }
        out.extend_from_slice(ident);
        if !(8 + len_di).is_multiple_of(2) {
            out.push(0);
        }
        for c in &node.children {
            if c.is_dir {
                walk(c, node.dir_no, out, big_endian);
            }
        }
    }
    walk(node, 1, &mut out, big_endian);
    out
}

fn write_dir_extent<B: BlockDevice>(dev: &mut B, node: &Node, parent: &Node) -> Result<(), Error> {
    let bs = LOGICAL_BLOCK_SIZE;
    let mut buf = alloc::vec![0u8; node.size as usize];
    let mut off = 0usize;
    let start = place_record(&mut off, rec_len(1));
    put_record(
        &mut buf,
        start,
        node.extent,
        node.size,
        FLAG_DIRECTORY,
        &[ID_SELF],
    );
    let start = place_record(&mut off, rec_len(1));
    put_record(
        &mut buf,
        start,
        parent.extent,
        parent.size,
        FLAG_DIRECTORY,
        &[ID_PARENT],
    );
    for c in &node.children {
        let ident: Vec<u8> = if c.is_dir {
            c.name.as_bytes().to_vec()
        } else {
            let mut v = c.name.as_bytes().to_vec();
            v.extend_from_slice(b";1");
            v
        };
        let flags = if c.is_dir { FLAG_DIRECTORY } else { 0 };
        let start = place_record(&mut off, rec_len(ident.len()));
        put_record(&mut buf, start, c.extent, c.size, flags, &ident);
    }
    let lba = node.extent as u64 * bs as u64 / dev.sector_size() as u64;
    dev.write_sectors(lba, &buf)?;
    Ok(())
}

fn write_file_extent<B: BlockDevice>(dev: &mut B, node: &Node) -> Result<(), Error> {
    let bs = LOGICAL_BLOCK_SIZE;
    let blocks = (node.size as usize).div_ceil(bs).max(1);
    let mut buf = alloc::vec![0u8; blocks * bs];
    buf[..node.data.len()].copy_from_slice(&node.data);
    let lba = node.extent as u64 * bs as u64 / dev.sector_size() as u64;
    dev.write_sectors(lba, &buf)
}

/// Build a minimal ISO9660 image on `dev` (volume id space-padded to 32
/// chars). The image size is the device size; the content must fit.
pub fn mkfs<B: BlockDevice>(dev: &mut B, volume_id: &str, files: &[MkEntry]) -> Result<(), Error> {
    let ss = dev.sector_size() as usize;
    if ss == 0 || !LOGICAL_BLOCK_SIZE.is_multiple_of(ss) {
        return Err(Error::UnsupportedSectorSize);
    }
    let volume_blocks = (dev.num_sectors() * ss as u64 / LOGICAL_BLOCK_SIZE as u64) as u32;
    let mut root = build_tree(files)?;
    let pt_l = path_table(&root, false);
    let pt_m = path_table(&root, true);
    let pt_blocks = (pt_l.len() as u64).div_ceil(LOGICAL_BLOCK_SIZE as u64) as u32;
    let first_data = PVD_BLOCK + 2 + 2 * pt_blocks;
    let used = assign_layout(&mut root, first_data);
    if used > volume_blocks {
        return Err(Error::NoSpace);
    }

    let bs = LOGICAL_BLOCK_SIZE;
    let to_lba = |block: u32| block as u64 * bs as u64 / ss as u64;

    // PVD
    let mut pvd = alloc::vec![0u8; bs];
    pvd[0] = VD_TYPE_PVD;
    pvd[1..6].copy_from_slice(STD_ID);
    pvd[6] = VD_VERSION;
    let sys_id = b"MOOSK";
    pvd[PVD_SYSTEM_ID..PVD_SYSTEM_ID + sys_id.len()].copy_from_slice(sys_id);
    pvd[PVD_SYSTEM_ID + sys_id.len()..PVD_VOLUME_ID].fill(b' ');
    let vid = volume_id.as_bytes();
    let vid_len = vid.len().min(32);
    pvd[PVD_VOLUME_ID..PVD_VOLUME_ID + vid_len].copy_from_slice(&vid[..vid_len]);
    pvd[PVD_VOLUME_ID + vid_len..PVD_VOLUME_ID + 32].fill(b' ');
    put_both_u32(&mut pvd, PVD_VOLUME_SPACE_SIZE, volume_blocks);
    put_both_u16(&mut pvd, PVD_VOLUME_SET_SIZE, 1);
    put_both_u16(&mut pvd, PVD_VOLUME_SEQ, 1);
    put_both_u32(&mut pvd, PVD_LOGICAL_BLOCK_SIZE, bs as u32);
    put_both_u32(&mut pvd, PVD_PATH_TABLE_SIZE, pt_l.len() as u32);
    pvd[PVD_L_PATH_TABLE..PVD_L_PATH_TABLE + 4].copy_from_slice(&(PVD_BLOCK + 2).to_le_bytes());
    pvd[PVD_M_PATH_TABLE..PVD_M_PATH_TABLE + 4]
        .copy_from_slice(&(PVD_BLOCK + 2 + pt_blocks).to_be_bytes());
    // the PVD's root record is the fixed 34-byte form (no padding byte)
    {
        let off = PVD_ROOT_RECORD;
        pvd[off] = DR_FIXED as u8;
        pvd[off + 1] = 0;
        put_both_u32(&mut pvd, off + DR_EXTENT, root.extent);
        put_both_u32(&mut pvd, off + DR_DATA_LENGTH, root.size);
        pvd[off + 18..off + 25].copy_from_slice(&RECORDING_TIME);
        pvd[off + DR_FLAGS] = FLAG_DIRECTORY;
        pvd[off + 26] = 0;
        pvd[off + 27] = 0;
        put_both_u16(&mut pvd, off + 28, 1);
        pvd[off + DR_LEN_FI] = 1;
        pvd[off + DR_IDENT] = ID_SELF;
    }
    let app_id = b"MOOS-FS MKFS-ISO9660";
    pvd[PVD_APP_ID..PVD_APP_ID + app_id.len()].copy_from_slice(app_id);
    for off in [PVD_CREATE_TIME, PVD_MOD_TIME, PVD_EFFECTIVE_TIME] {
        pvd[off..off + 17].copy_from_slice(DEC_TIME);
    }
    pvd[PVD_EXPIRE_TIME..PVD_EXPIRE_TIME + 17].copy_from_slice(b"0000000000000000\x00");
    pvd[497] = 1; // file structure version
    dev.write_sectors(to_lba(PVD_BLOCK), &pvd)?;

    // volume descriptor set terminator
    let mut term = alloc::vec![0u8; bs];
    term[0] = VD_TYPE_TERMINATOR;
    term[1..6].copy_from_slice(STD_ID);
    term[6] = VD_VERSION;
    dev.write_sectors(to_lba(PVD_BLOCK + 1), &term)?;

    // L + M path tables
    for (block, pt) in [(PVD_BLOCK + 2, &pt_l), (PVD_BLOCK + 2 + pt_blocks, &pt_m)] {
        let mut buf = alloc::vec![0u8; pt_blocks as usize * bs];
        buf[..pt.len()].copy_from_slice(pt);
        dev.write_sectors(to_lba(block), &buf)?;
    }

    // directory extents (the root's parent is the root itself)
    fn walk_dirs<B: BlockDevice>(dev: &mut B, node: &Node, parent: &Node) -> Result<(), Error> {
        write_dir_extent(dev, node, parent)?;
        for c in &node.children {
            if c.is_dir {
                walk_dirs(dev, c, node)?;
            }
        }
        Ok(())
    }
    walk_dirs(dev, &root, &root)?;

    fn walk_files<B: BlockDevice>(dev: &mut B, node: &Node) -> Result<(), Error> {
        for c in &node.children {
            if c.is_dir {
                walk_files(dev, c)?;
            } else {
                write_file_extent(dev, c)?;
            }
        }
        Ok(())
    }
    walk_files(dev, &root)?;
    dev.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::MemDisk;
    use crate::fs::{self, FileSystem};

    /// 2048 sectors of 512 B = 1 MiB image.
    const IMG_SECTORS: u64 = 2048;

    fn mk_iso(files: &[MkEntry]) -> MemDisk {
        let mut d = MemDisk::new(IMG_SECTORS, 512);
        mkfs(&mut d, "MOOSK TEST", files).unwrap();
        d
    }

    fn fixture_files() -> Vec<(String, Vec<u8>)> {
        vec![
            ("/HELLO.TXT".to_string(), b"Hello, ISO9660!".to_vec()),
            ("/DOCS/A.TXT".to_string(), b"aaaa".to_vec()),
            ("/DOCS/DEEP/BIG.BIN".to_string(), alloc::vec![b'x'; 5000]),
        ]
    }

    fn mounted() -> Iso9660<MemDisk> {
        let files = fixture_files();
        let entries: Vec<MkEntry> = files
            .iter()
            .map(|(p, d)| MkEntry { path: p, data: d })
            .collect();
        let mut d = mk_iso(&entries);
        assert_eq!(fs::detect(&mut d), Ok(fs::FsKind::Iso9660));
        Iso9660::mount(d).unwrap()
    }

    #[test]
    fn detect_finds_iso9660() {
        let files = fixture_files();
        let entries: Vec<MkEntry> = files
            .iter()
            .map(|(p, d)| MkEntry { path: p, data: d })
            .collect();
        let mut d = mk_iso(&entries);
        assert_eq!(fs::detect(&mut d), Ok(fs::FsKind::Iso9660));
    }

    #[test]
    fn lookup_read_dir_read_file() {
        let mut fs = mounted();
        let root = fs.lookup("/").unwrap();
        assert!(root.is_dir());
        assert_eq!(root.name, "/");
        let entries = fs.read_dir("/").unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"HELLO.TXT") && names.contains(&"DOCS"));
        assert!(!names.iter().any(|n| n.is_empty()));

        let e = fs.lookup("/HELLO.TXT").unwrap();
        assert!(!e.is_dir());
        assert_eq!(e.size, 15);
        let mut buf = [0u8; 64];
        let n = fs.read_file("/HELLO.TXT", 0, &mut buf).unwrap();
        assert_eq!(n, 15);
        assert_eq!(&buf[..n], b"Hello, ISO9660!");
        let n = fs.read_file("/HELLO.TXT", 7, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"ISO9660!");
        assert_eq!(fs.read_file("/HELLO.TXT", 15, &mut buf).unwrap(), 0);
        // case-insensitive lookup, nested path, offset capped by size and buf
        let mut buf = [0u8; 8];
        let n = fs.read_file("/docs/deep/big.bin", 4990, &mut buf).unwrap();
        assert_eq!(n, 8);
        let mut buf = [0u8; 16];
        let n = fs.read_file("/docs/deep/big.bin", 4995, &mut buf).unwrap();
        assert_eq!(n, 5);
        assert_eq!(&buf[..n], &[b'x'; 5]);
        assert_eq!(fs.lookup("/NOPE.TXT"), Err(Error::NotFound));
        assert_eq!(fs.read_file("/DOCS", 0, &mut buf), Err(Error::IsADirectory));
        assert_eq!(fs.lookup("/HELLO.TXT/X"), Err(Error::NotADirectory));
    }

    #[test]
    fn handles_and_readonly_ops() {
        let mut fs = mounted();
        let h = fs.open("/HELLO.TXT", false, 0).unwrap();
        let mut buf = [0u8; 64];
        let n = fs.read_handle(&h, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"Hello, ISO9660!");
        assert_eq!(fs.stat_handle(&h).unwrap().size, 15);
        fs.close_handle(h).unwrap();
        assert_eq!(fs.open("/X.TXT", true, 0).unwrap_err(), Error::ReadOnly);
        assert_eq!(fs.write_at("/HELLO.TXT", 0, b"z"), Err(Error::ReadOnly));
        assert_eq!(fs.create("/X.TXT", 0), Err(Error::ReadOnly));
        assert_eq!(fs.mkdir("/D"), Err(Error::ReadOnly));
        assert_eq!(fs.unlink("/HELLO.TXT"), Err(Error::ReadOnly));
        let mut h = fs.open("/HELLO.TXT", false, 0).unwrap();
        assert_eq!(fs.truncate_handle(&mut h, 0), Err(Error::ReadOnly));
        assert_eq!(fs.flush(), Ok(()));
    }

    #[test]
    fn multi_block_directory() {
        // 200 files force the root extent past one 2048-byte block
        let files: Vec<(String, Vec<u8>)> = (0..200)
            .map(|i| {
                (
                    format!("/F{i:03}.TXT"),
                    alloc::vec![b'a' + (i % 26) as u8; i % 7],
                )
            })
            .collect();
        let entries: Vec<MkEntry> = files
            .iter()
            .map(|(p, d)| MkEntry { path: p, data: d })
            .collect();
        let mut fs = Iso9660::mount(mk_iso(&entries)).unwrap();
        let root = fs.lookup("/").unwrap();
        assert!(root.size as usize > LOGICAL_BLOCK_SIZE);
        assert_eq!(fs.read_dir("/").unwrap().len(), 200);
        let mut buf = [0u8; 8];
        let n = fs.read_file("/F199.TXT", 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], &[b'a' + (199 % 26) as u8; 199 % 7]);
    }

    #[test]
    fn rejects_non_iso() {
        // 128 KiB of zeros: the PVD sector is readable but has no CD001
        let d = MemDisk::new(256, 512);
        assert_eq!(Iso9660::mount(d).map(|_| ()), Err(Error::NotIso9660));
        let mut d = MemDisk::new(256, 512);
        assert_eq!(fs::detect(&mut d), Err(Error::Unsupported));
    }

    #[test]
    fn pvd_and_path_table_are_written() {
        let mut fs = mounted();
        let mut pvd = alloc::vec![0u8; LOGICAL_BLOCK_SIZE];
        fs.read_bytes(PVD_BLOCK as u64 * LOGICAL_BLOCK_SIZE as u64, &mut pvd)
            .unwrap();
        assert_eq!(pvd[0], VD_TYPE_PVD);
        assert_eq!(&pvd[1..6], STD_ID);
        assert_eq!(le_u32(&pvd, PVD_L_PATH_TABLE), PVD_BLOCK + 2);
        assert!(le_u32(&pvd, PVD_PATH_TABLE_SIZE) > 0);
        // L path table: first record is the root (LEN_DI=1, ident 0)
        let mut pt = alloc::vec![0u8; LOGICAL_BLOCK_SIZE];
        fs.read_bytes((PVD_BLOCK + 2) as u64 * LOGICAL_BLOCK_SIZE as u64, &mut pt)
            .unwrap();
        assert_eq!(pt[0], 1);
        assert_eq!(pt[8], ID_SELF);
    }
}
