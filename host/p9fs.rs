//! Vendored from ~/dev/projects/050-9p-fs (fs.rs) for the host runner's --9p
//! virtio-9p device; only module paths adjusted.

//! The runtime-agnostic filesystem trait. Sync and std-only on purpose:
//! any backend (passthrough, overlay, in-memory) implements this, and async
//! runtimes (tokio in server.rs) sit on top of it, not inside it.

use std::fmt;
use std::io;

use crate::p9proto::{DirEntry, GetAttr, Qid, SetAttr};

/// Linux errno values; 9P2000.L carries one in an `Rlerror` (there is no
/// error string in the wire format, and host errno numbers are not Linux's).
pub mod errno {
    pub const EPERM: u32 = 1;
    pub const ENOENT: u32 = 2;
    pub const EIO: u32 = 5;
    pub const EBADF: u32 = 9;
    pub const EACCES: u32 = 13;
    pub const EEXIST: u32 = 17;
    pub const ENOTDIR: u32 = 20;
    pub const EISDIR: u32 = 21;
    pub const EINVAL: u32 = 22;
    pub const ENOSPC: u32 = 28;
    pub const ENAMETOOLONG: u32 = 36;
    pub const ENOTEMPTY: u32 = 39;
    pub const EROFS: u32 = 30;
    pub const EPROTO: u32 = 71;
}

/// Linux errno for a host I/O error, picked by kind because the host's own
/// numbers differ above the first few values (e.g. ENAMETOOLONG is 63 on
/// Darwin, 36 on Linux).
fn errno_of(e: &io::Error) -> u32 {
    use io::ErrorKind;
    match e.kind() {
        ErrorKind::NotFound => errno::ENOENT,
        ErrorKind::PermissionDenied => errno::EACCES,
        ErrorKind::AlreadyExists => errno::EEXIST,
        ErrorKind::NotADirectory => errno::ENOTDIR,
        ErrorKind::IsADirectory => errno::EISDIR,
        ErrorKind::DirectoryNotEmpty => errno::ENOTEMPTY,
        ErrorKind::InvalidInput => errno::EINVAL,
        ErrorKind::StorageFull => errno::ENOSPC,
        ErrorKind::ReadOnlyFilesystem => errno::EROFS,
        ErrorKind::InvalidFilename => errno::ENAMETOOLONG,
        _ => errno::EIO,
    }
}

/// Filesystem operation error: the Linux errno the client sees plus a message
/// for the runner's own diagnostics.
#[derive(Debug)]
pub struct Error {
    pub errno: u32,
    pub msg: String,
}

impl Error {
    pub fn new(errno: u32, msg: impl Into<String>) -> Self {
        Error {
            errno,
            msg: msg.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.msg)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error {
            errno: errno_of(&e),
            msg: e.to_string(),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// An open file handle returned by [`Fs::lopen`]/[`Fs::lcreate`]. Positional
/// read/write (no seek): 9P reads and writes carry an explicit offset.
pub trait File: Send + Sync {
    fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize>;
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<usize>;
}

/// A filesystem backend. All operations are keyed by qid; the server maps
/// fids to qids, the backend never sees fids. `walk` resolves a single path
/// component — the server loops it for multi-element walks.
pub trait Fs: Send + Sync {
    /// Qid of the filesystem root (what Rattach returns).
    fn root(&self) -> Qid;
    /// Resolve one path component below `qid`.
    fn walk(&self, qid: &Qid, name: &str) -> Result<Qid>;
    /// Full attribute set (the Rgetattr payload).
    fn getattr(&self, qid: &Qid) -> Result<GetAttr>;
    /// List a directory. `offset` is the 1-based index of each entry, which
    /// is what 9P readdir returns to the client.
    fn read_dir(&self, qid: &Qid) -> Result<Vec<DirEntry>>;
    /// Open `qid` for I/O. `flags` are proto::oflag bits.
    fn lopen(&self, qid: &Qid, flags: u32) -> Result<Box<dyn File>>;
    /// Create `name` inside directory `qid` and return it open.
    fn lcreate(&self, qid: &Qid, name: &str, flags: u32, mode: u32)
        -> Result<(Qid, Box<dyn File>)>;
    /// Create the directory `name` inside directory `qid`.
    fn mkdir(&self, qid: &Qid, name: &str, mode: u32) -> Result<Qid>;
    /// Apply the fields selected by `attr.valid` (proto::setattr_valid bits).
    fn setattr(&self, qid: &Qid, attr: &SetAttr) -> Result<()>;
    fn remove(&self, qid: &Qid) -> Result<()>;
}
