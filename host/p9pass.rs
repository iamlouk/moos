//! Passthrough backend: serves a real host directory through the `Fs` trait
//! (vendored from ~/dev/projects/050-9p-fs for the host runner's --9p device;
//! lopen accepts directories because the moosk client lopens a directory
//! before Treaddir, like QEMU's server).
//!
//! qid.path is the host inode number; a qid -> path map is filled in lazily
//! as walks and creates resolve names and dropped by `forget` once no fid
//! references the qid.
//!
//! Known limitation: qid.path = inode aliases hard links (two names, one
//! inode, one remembered path). TODO: cap the map if a client ever lists
//! huge directories, whose entries are remembered but never clunked.

use std::collections::HashMap;
use std::fs::{self, File as HostFile, Metadata};
use std::io;
use std::os::unix::fs::{chown, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use crate::p9fs::{errno, Error, File, Fs, Result};
use crate::p9proto::{
    getattr_valid, oflag, setattr_valid, DirEntry, GetAttr, Qid, SetAttr, MODE_MASK, QT_DIR,
};

pub struct Passthrough {
    root: PathBuf,
    root_qid: Qid,
    /// qid.path (host inode) -> host path, learned during walk/lcreate.
    paths: Mutex<HashMap<u64, PathBuf>>,
}

impl Passthrough {
    pub fn new(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        let md = fs::metadata(&root)?;
        if !md.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "root is not a directory",
            ));
        }
        let root_qid = qid_of(&md);
        let mut paths = HashMap::new();
        paths.insert(root_qid.path, root.clone());
        Ok(Passthrough {
            root,
            root_qid,
            paths: Mutex::new(paths),
        })
    }

    /// Lock the path map, recovering from poisoning instead of panicking:
    /// a panicked holder must not take down every later filesystem operation.
    fn paths(&self) -> MutexGuard<'_, HashMap<u64, PathBuf>> {
        self.paths.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn path_of(&self, qid: &Qid) -> Result<PathBuf> {
        if qid.path == self.root_qid.path {
            return Ok(self.root.clone());
        }
        self.paths()
            .get(&qid.path)
            .cloned()
            .ok_or_else(|| Error::new(errno::EIO, format!("unknown qid path {}", qid.path)))
    }

    fn remember(&self, md: &Metadata, path: PathBuf) -> Qid {
        let qid = qid_of(md);
        self.paths().insert(qid.path, path);
        qid
    }

    /// Drop the path remembered for `qid`; the caller must ensure no fid can
    /// still reach it.
    pub fn forget(&self, qid: &Qid) {
        if qid.path != self.root_qid.path {
            self.paths().remove(&qid.path);
        }
    }

    /// Number of cached qid -> path entries (tests only).
    #[cfg(test)]
    pub fn cached_paths(&self) -> usize {
        self.paths().len()
    }
}

fn qid_of(md: &Metadata) -> Qid {
    let mut ty = 0u8;
    if md.is_dir() {
        ty |= QT_DIR;
    }
    Qid {
        ty,
        version: md.mtime() as u32,
        path: md.ino(),
    }
}

fn getattr_of(md: &Metadata) -> GetAttr {
    // full unix mode incl. S_IFMT type bits, as the v9fs client expects
    let mode = md.mode();
    GetAttr {
        valid: getattr_valid::ALL,
        qid: qid_of(md),
        mode,
        uid: md.uid(),
        gid: md.gid(),
        nlink: md.nlink(),
        rdev: md.rdev(),
        size: md.len(),
        blksize: md.blksize(),
        blocks: md.blocks(),
        atime_sec: md.atime() as u64,
        atime_nsec: md.atime_nsec() as u64,
        mtime_sec: md.mtime() as u64,
        mtime_nsec: md.mtime_nsec() as u64,
        ctime_sec: md.ctime() as u64,
        ctime_nsec: md.ctime_nsec() as u64,
        btime_sec: 0,
        btime_nsec: 0,
        gen: 0,
        data_version: 0,
    }
}

/// Open host file behind a `File` trait object.
struct HostFileHandle {
    file: HostFile,
}

impl File for HostFileHandle {
    fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        Ok(self.file.read_at(buf, offset)?)
    }
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<usize> {
        Ok(self.file.write_at(data, offset)?)
    }
}

/// Host open options for 9P `flags` (O_RDONLY and O_EXEC both map to read-only).
fn host_opts(flags: u32) -> fs::OpenOptions {
    let mut opts = fs::OpenOptions::new();
    match flags & oflag::O_ACCMODE {
        oflag::O_WRONLY => {
            opts.write(true);
        }
        oflag::O_RDWR => {
            opts.read(true).write(true);
        }
        _ => {
            opts.read(true);
        }
    }
    opts.truncate(flags & oflag::O_TRUNC != 0);
    opts
}

impl Fs for Passthrough {
    fn root(&self) -> Qid {
        self.root_qid
    }

    fn walk(&self, qid: &Qid, name: &str) -> Result<Qid> {
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(Error::new(errno::EINVAL, "invalid walk component"));
        }
        let parent = self.path_of(qid)?;
        let child = parent.join(name);
        let md = fs::metadata(&child)
            .map_err(|e| Error::new(errno::ENOENT, format!("walk {name}: {e}")))?;
        Ok(self.remember(&md, child))
    }

    fn getattr(&self, qid: &Qid) -> Result<GetAttr> {
        let path = self.path_of(qid)?;
        let md = fs::metadata(&path)?;
        Ok(getattr_of(&md))
    }

    fn read_dir(&self, qid: &Qid) -> Result<Vec<DirEntry>> {
        let path = self.path_of(qid)?;
        let md = fs::metadata(&path)?;
        if !md.is_dir() {
            return Err(Error::new(errno::ENOTDIR, "not a directory"));
        }
        let mut entries: Vec<_> = fs::read_dir(&path)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        let mut out = Vec::with_capacity(entries.len());
        for (i, entry) in entries.iter().enumerate() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let emd = entry.metadata()?;
            let qid = self.remember(&emd, entry.path());
            out.push(DirEntry {
                qid,
                offset: (i + 1) as u64,
                ty: qid.ty,
                name,
            });
        }
        Ok(out)
    }

    fn lopen(&self, qid: &Qid, flags: u32) -> Result<Box<dyn File>> {
        let path = self.path_of(qid)?;
        let md = fs::metadata(&path)?;
        if md.is_dir() {
            // directories are lopened for Treaddir only; the handle is
            // never read/written (QEMU's 9p server accepts dir lopen too)
            let file = fs::File::open(&path)?;
            return Ok(Box::new(HostFileHandle { file }));
        }
        let file = host_opts(flags).open(&path)?;
        Ok(Box::new(HostFileHandle { file }))
    }

    fn lcreate(
        &self,
        qid: &Qid,
        name: &str,
        flags: u32,
        mode: u32,
    ) -> Result<(Qid, Box<dyn File>)> {
        let dir = self.path_of(qid)?;
        let md = fs::metadata(&dir)?;
        if !md.is_dir() {
            return Err(Error::new(errno::ENOTDIR, "lcreate in non-directory"));
        }
        let path = dir.join(name);
        // Tlcreate always creates; whether an existing file keeps its contents
        // is up to O_TRUNC (an unconditional truncate lost data on touch).
        let mut opts = host_opts(flags);
        opts.create(true).mode(mode & MODE_MASK);
        if flags & oflag::O_EXCL != 0 {
            opts.create_new(true);
        }
        let file = opts.open(&path)?;
        let md = file.metadata()?;
        let qid = self.remember(&md, path);
        Ok((qid, Box::new(HostFileHandle { file })))
    }

    fn mkdir(&self, qid: &Qid, name: &str, mode: u32) -> Result<Qid> {
        let dir = self.path_of(qid)?;
        let path = dir.join(name);
        fs::create_dir(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode & MODE_MASK))?;
        Ok(self.remember(&fs::metadata(&path)?, path))
    }

    fn setattr(&self, qid: &Qid, attr: &SetAttr) -> Result<()> {
        let path = self.path_of(qid)?;
        let v = attr.valid;
        if v & setattr_valid::MODE != 0 {
            fs::set_permissions(&path, fs::Permissions::from_mode(attr.mode & MODE_MASK))?;
        }
        if v & setattr_valid::UID != 0 || v & setattr_valid::GID != 0 {
            let md = fs::metadata(&path)?;
            let uid = if v & setattr_valid::UID != 0 {
                attr.uid
            } else {
                md.uid()
            };
            let gid = if v & setattr_valid::GID != 0 {
                attr.gid
            } else {
                md.gid()
            };
            chown(&path, Some(uid), Some(gid)).map_err(Error::from)?;
        }
        if v & setattr_valid::SIZE != 0 {
            let f = fs::OpenOptions::new().write(true).open(&path)?;
            f.set_len(attr.size)?;
        }
        // atime/mtime updates are not applied (no std API); clients rarely need them
        Ok(())
    }

    fn remove(&self, qid: &Qid) -> Result<()> {
        if qid.path == self.root_qid.path {
            return Err(Error::new(errno::EPERM, "cannot remove the share root"));
        }
        let path = self.path_of(qid)?;
        let md = fs::metadata(&path)?;
        if md.is_dir() {
            fs::remove_dir(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
        Ok(())
    }
}
