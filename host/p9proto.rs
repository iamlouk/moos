//! Vendored from ~/dev/projects/050-9p-fs (proto.rs) for the host runner's --9p
//! virtio-9p device; only module paths adjusted.

//! 9P2000.L wire protocol: message codec (pure encode/decode over bytes,
//! no I/O) plus the shared wire types. All sizes and type tags are named
//! constants — no magic numbers.
//!
//! Note the 9P2000.L message numbering: the 100-series holds
//! version/auth/attach/flush/walk/read/write/clunk/remove, while the ".L"
//! operations live in the low range (lopen=12, lcreate=14, getattr=24,
//! setattr=26, readdir=40). The classic-9P2000 tags (Topen=112, Tstat=124,
//! ...) do NOT exist in 9P2000.L.

/// 9P2000.L message type tags.
pub mod tag {
    /// Rlerror: the only error reply in 9P2000.L (a u32 errno, no string).
    pub const R_LERROR: u8 = 7;
    pub const T_STATFS: u8 = 8;
    pub const R_STATFS: u8 = 9;
    pub const T_LOPEN: u8 = 12;
    pub const R_LOPEN: u8 = 13;
    pub const T_LCREATE: u8 = 14;
    pub const R_LCREATE: u8 = 15;
    pub const T_MKDIR: u8 = 72;
    pub const R_MKDIR: u8 = 73;
    pub const T_GETATTR: u8 = 24;
    pub const R_GETATTR: u8 = 25;
    pub const T_SETATTR: u8 = 26;
    pub const R_SETATTR: u8 = 27;
    pub const T_READDIR: u8 = 40;
    pub const R_READDIR: u8 = 41;
    pub const T_VERSION: u8 = 100;
    pub const R_VERSION: u8 = 101;
    pub const T_AUTH: u8 = 102;
    pub const R_AUTH: u8 = 103;
    pub const T_ATTACH: u8 = 104;
    pub const R_ATTACH: u8 = 105;
    pub const T_FLUSH: u8 = 108;
    pub const R_FLUSH: u8 = 109;
    pub const T_WALK: u8 = 110;
    pub const R_WALK: u8 = 111;
    pub const T_READ: u8 = 116;
    pub const R_READ: u8 = 117;
    pub const T_WRITE: u8 = 118;
    pub const R_WRITE: u8 = 119;
    pub const T_CLUNK: u8 = 120;
    pub const R_CLUNK: u8 = 121;
    pub const T_REMOVE: u8 = 122;
    pub const R_REMOVE: u8 = 123;
}

/// Linux-style open flags carried by Tlopen/Tlcreate in 9P2000.L.
pub mod oflag {
    pub const O_RDONLY: u32 = 0;
    pub const O_WRONLY: u32 = 1;
    pub const O_RDWR: u32 = 2;
    /// access-mode bits of a Tlopen/Tlcreate flags word
    pub const O_ACCMODE: u32 = 0o3;
    pub const O_CREAT: u32 = 0o100;
    pub const O_EXCL: u32 = 0o200;
    pub const O_TRUNC: u32 = 0o1000;
    pub const O_APPEND: u32 = 0o2000;
}

/// Validity bits of the Tsetattr `valid` mask.
pub mod setattr_valid {
    pub const MODE: u32 = 1;
    pub const UID: u32 = 2;
    pub const GID: u32 = 4;
    pub const SIZE: u32 = 8;
    pub const ATIME: u32 = 16;
    pub const MTIME: u32 = 32;
    pub const ATIME_SET: u32 = 128;
    pub const MTIME_SET: u32 = 256;
}

/// The tag used by Tversion/Rversion before a session is negotiated.
pub const NOTAG: u16 = 0xFFFF;
/// Fid value meaning "no fid" (e.g. afid when no auth is used).
pub const NOFID: u32 = 0xFFFF_FFFF;
/// Maximum number of path elements in a Twalk.
pub const MAX_WELEM: usize = 16;
/// Sanity cap on a single message; anything larger is a protocol violation.
pub const MAX_MSG_SIZE: u32 = 1024 * 1024;
/// Bytes of the leading size field alone.
pub const SIZE_LEN: usize = 4;
/// Header bytes every message starts with: size[4] type[1] tag[2].
pub const MSG_HEADER_LEN: usize = 7;
/// Header of an Rread/Rreaddir reply: size[4] type[1] tag[2] count[4].
/// The data payload of such a reply can therefore be at most msize minus this.
pub const REPLY_DATA_HEADER_LEN: u32 = 11;
/// Subtracted from msize to compute the iounit reported in Rlopen/Rlcreate.
pub const IOUNIT_SLACK: u32 = 24;
/// Longest encodable 9P string (2-byte length prefix).
pub const MAX_STRING_LEN: usize = u16::MAX as usize;
/// Fixed byte length of an Rgetattr payload.
pub const GETATTR_LEN: usize = 153;
/// Rgetattr `valid` mask bits (which fields of the reply are meaningful).
pub mod getattr_valid {
    pub const MODE: u64 = 0x1;
    pub const UID: u64 = 0x2;
    pub const GID: u64 = 0x4;
    pub const NLINK: u64 = 0x8;
    pub const RDEV: u64 = 0x10;
    pub const SIZE: u64 = 0x20;
    pub const BLKSIZE: u64 = 0x40;
    pub const BLOCKS: u64 = 0x80;
    pub const ATIME: u64 = 0x100;
    pub const MTIME: u64 = 0x200;
    pub const CTIME: u64 = 0x400;
    pub const BTIME: u64 = 0x800;
    pub const GEN: u64 = 0x1000;
    pub const DATA_VERSION: u64 = 0x2000;
    /// All fields this crate fills in.
    pub const ALL: u64 = 0x3FFF;
}

/// qid.type bit: entry is a directory.
pub const QT_DIR: u8 = 0x80;
/// getattr.mode carries unix S_IFMT type bits (what the Linux v9fs client
/// expects), plus permission bits — NOT the Plan 9 DM* high bits.
/// mode bit in getattr.mode: directory (unix S_IFDIR).
pub const MODE_DIR: u32 = 0o040_000;
/// All unix mode bits a Tlcreate/lcreate mode or a chmod may set.
pub const MODE_MASK: u32 = 0o7777;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Qid {
    pub ty: u8,
    pub version: u32,
    pub path: u64,
}

/// Rgetattr payload (9P2000.L getattr result).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetAttr {
    pub valid: u64,
    pub qid: Qid,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub nlink: u64,
    pub rdev: u64,
    pub size: u64,
    pub blksize: u64,
    pub blocks: u64,
    pub atime_sec: u64,
    pub atime_nsec: u64,
    pub mtime_sec: u64,
    pub mtime_nsec: u64,
    pub ctime_sec: u64,
    pub ctime_nsec: u64,
    pub btime_sec: u64,
    pub btime_nsec: u64,
    pub gen: u64,
    pub data_version: u64,
}

/// Tsetattr payload: `valid` says which of the other fields to apply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetAttr {
    pub valid: u32,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub atime_sec: u64,
    pub atime_nsec: u64,
    pub mtime_sec: u64,
    pub mtime_nsec: u64,
}

/// One decoded 9P2000.L message. Requests (T*) are what a server receives,
/// replies (R*) what a client receives; the codec handles both directions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    TVersion {
        tag: u16,
        msize: u32,
        version: String,
    },
    RVersion {
        tag: u16,
        msize: u32,
        version: String,
    },
    TAuth {
        tag: u16,
        afid: u32,
        uname: String,
        aname: String,
    },
    RAuth {
        tag: u16,
        aqid: Qid,
    },
    TAttach {
        tag: u16,
        fid: u32,
        afid: u32,
        uname: String,
        aname: String,
        n_uname: u32,
    },
    RAttach {
        tag: u16,
        qid: Qid,
    },
    RLerror {
        tag: u16,
        errno: u32,
    },
    TFlush {
        tag: u16,
        oldtag: u16,
    },
    RFlush {
        tag: u16,
    },
    TWalk {
        tag: u16,
        fid: u32,
        newfid: u32,
        names: Vec<String>,
    },
    RWalk {
        tag: u16,
        qids: Vec<Qid>,
    },
    TLOpen {
        tag: u16,
        fid: u32,
        flags: u32,
    },
    RLOpen {
        tag: u16,
        qid: Qid,
        iounit: u32,
    },
    TLCreate {
        tag: u16,
        fid: u32,
        name: String,
        flags: u32,
        mode: u32,
        gid: u32,
    },
    RLCreate {
        tag: u16,
        qid: Qid,
        iounit: u32,
    },
    TMkdir {
        tag: u16,
        fid: u32,
        name: String,
        mode: u32,
        gid: u32,
    },
    RMkdir {
        tag: u16,
        qid: Qid,
    },
    TGetattr {
        tag: u16,
        fid: u32,
        mask: u64,
    },
    RGetattr {
        tag: u16,
        attr: Box<GetAttr>,
    },
    TSetattr {
        tag: u16,
        fid: u32,
        attr: Box<SetAttr>,
    },
    RSetattr {
        tag: u16,
    },
    TRead {
        tag: u16,
        fid: u32,
        offset: u64,
        count: u32,
    },
    RRead {
        tag: u16,
        data: Vec<u8>,
    },
    TWrite {
        tag: u16,
        fid: u32,
        offset: u64,
        data: Vec<u8>,
    },
    RWrite {
        tag: u16,
        count: u32,
    },
    TClunk {
        tag: u16,
        fid: u32,
    },
    RClunk {
        tag: u16,
    },
    TRemove {
        tag: u16,
        fid: u32,
    },
    RRemove {
        tag: u16,
    },
    TReaddir {
        tag: u16,
        fid: u32,
        offset: u64,
        count: u32,
    },
    RReaddir {
        tag: u16,
        data: Vec<u8>,
    },
}

impl Msg {
    /// The message type byte of this message.
    pub fn type_byte(&self) -> u8 {
        match self {
            Msg::TVersion { .. } => tag::T_VERSION,
            Msg::RVersion { .. } => tag::R_VERSION,
            Msg::TAuth { .. } => tag::T_AUTH,
            Msg::RAuth { .. } => tag::R_AUTH,
            Msg::TAttach { .. } => tag::T_ATTACH,
            Msg::RAttach { .. } => tag::R_ATTACH,
            Msg::RLerror { .. } => tag::R_LERROR,
            Msg::TFlush { .. } => tag::T_FLUSH,
            Msg::RFlush { .. } => tag::R_FLUSH,
            Msg::TWalk { .. } => tag::T_WALK,
            Msg::RWalk { .. } => tag::R_WALK,
            Msg::TLOpen { .. } => tag::T_LOPEN,
            Msg::RLOpen { .. } => tag::R_LOPEN,
            Msg::TLCreate { .. } => tag::T_LCREATE,
            Msg::RLCreate { .. } => tag::R_LCREATE,
            Msg::TMkdir { .. } => tag::T_MKDIR,
            Msg::RMkdir { .. } => tag::R_MKDIR,
            Msg::TGetattr { .. } => tag::T_GETATTR,
            Msg::RGetattr { .. } => tag::R_GETATTR,
            Msg::TSetattr { .. } => tag::T_SETATTR,
            Msg::RSetattr { .. } => tag::R_SETATTR,
            Msg::TRead { .. } => tag::T_READ,
            Msg::RRead { .. } => tag::R_READ,
            Msg::TWrite { .. } => tag::T_WRITE,
            Msg::RWrite { .. } => tag::R_WRITE,
            Msg::TClunk { .. } => tag::T_CLUNK,
            Msg::RClunk { .. } => tag::R_CLUNK,
            Msg::TRemove { .. } => tag::T_REMOVE,
            Msg::RRemove { .. } => tag::R_REMOVE,
            Msg::TReaddir { .. } => tag::T_READDIR,
            Msg::RReaddir { .. } => tag::R_READDIR,
        }
    }

    /// The tag carried by this message.
    pub fn tag(&self) -> u16 {
        match self {
            Msg::TVersion { tag, .. }
            | Msg::RVersion { tag, .. }
            | Msg::TAuth { tag, .. }
            | Msg::RAuth { tag, .. }
            | Msg::TAttach { tag, .. }
            | Msg::RAttach { tag, .. }
            | Msg::RLerror { tag, .. }
            | Msg::TFlush { tag, .. }
            | Msg::RFlush { tag, .. }
            | Msg::TWalk { tag, .. }
            | Msg::RWalk { tag, .. }
            | Msg::TLOpen { tag, .. }
            | Msg::RLOpen { tag, .. }
            | Msg::TLCreate { tag, .. }
            | Msg::RLCreate { tag, .. }
            | Msg::TMkdir { tag, .. }
            | Msg::RMkdir { tag, .. }
            | Msg::TGetattr { tag, .. }
            | Msg::RGetattr { tag, .. }
            | Msg::TSetattr { tag, .. }
            | Msg::RSetattr { tag, .. }
            | Msg::TRead { tag, .. }
            | Msg::RRead { tag, .. }
            | Msg::TWrite { tag, .. }
            | Msg::RWrite { tag, .. }
            | Msg::TClunk { tag, .. }
            | Msg::RClunk { tag, .. }
            | Msg::TRemove { tag, .. }
            | Msg::RRemove { tag, .. }
            | Msg::TReaddir { tag, .. }
            | Msg::RReaddir { tag, .. } => *tag,
        }
    }
}

/// Errors of the wire codec itself (truncated/malformed messages).
#[derive(Debug)]
pub struct ProtoError(pub String);

impl std::fmt::Display for ProtoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "9p protocol error: {}", self.0)
    }
}

impl std::error::Error for ProtoError {}

type PResult<T> = Result<T, ProtoError>;

fn err<T>(msg: impl Into<String>) -> PResult<T> {
    Err(ProtoError(msg.into()))
}

/// Validate a raw message size from the wire. Shared by the sync transport
/// and the async server so both enforce the same bounds.
pub fn check_msg_size(size: u32) -> PResult<()> {
    if (size as usize) < MSG_HEADER_LEN || size > MAX_MSG_SIZE {
        return err(format!("bad message size {size}"));
    }
    Ok(())
}

/// Cursor writer for encoding messages.
struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Writer { buf: Vec::new() }
    }
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        assert!(s.len() <= MAX_STRING_LEN, "9p string too long to encode");
        self.u16(s.len() as u16);
        self.buf.extend_from_slice(s.as_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }
    fn qid(&mut self, q: &Qid) {
        self.u8(q.ty);
        self.u32(q.version);
        self.u64(q.path);
    }
    fn getattr(&mut self, a: &GetAttr) {
        self.u64(a.valid);
        self.qid(&a.qid);
        self.u32(a.mode);
        self.u32(a.uid);
        self.u32(a.gid);
        self.u64(a.nlink);
        self.u64(a.rdev);
        self.u64(a.size);
        self.u64(a.blksize);
        self.u64(a.blocks);
        self.u64(a.atime_sec);
        self.u64(a.atime_nsec);
        self.u64(a.mtime_sec);
        self.u64(a.mtime_nsec);
        self.u64(a.ctime_sec);
        self.u64(a.ctime_nsec);
        self.u64(a.btime_sec);
        self.u64(a.btime_nsec);
        self.u64(a.gen);
        self.u64(a.data_version);
    }
    fn setattr(&mut self, a: &SetAttr) {
        self.u32(a.valid);
        self.u32(a.mode);
        self.u32(a.uid);
        self.u32(a.gid);
        self.u64(a.size);
        self.u64(a.atime_sec);
        self.u64(a.atime_nsec);
        self.u64(a.mtime_sec);
        self.u64(a.mtime_nsec);
    }
}

/// Cursor reader for decoding messages.
struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Reader { buf, pos: 0 }
    }
    fn take(&mut self, n: usize) -> PResult<&'a [u8]> {
        if self.buf.len() - self.pos < n {
            return err("truncated message");
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> PResult<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> PResult<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> PResult<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> PResult<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn str(&mut self) -> PResult<String> {
        let len = self.u16()? as usize;
        let b = self.take(len)?;
        String::from_utf8(b.to_vec()).map_err(|_| ProtoError("invalid utf-8 string".into()))
    }
    fn qid(&mut self) -> PResult<Qid> {
        Ok(Qid {
            ty: self.u8()?,
            version: self.u32()?,
            path: self.u64()?,
        })
    }
    fn getattr(&mut self) -> PResult<GetAttr> {
        Ok(GetAttr {
            valid: self.u64()?,
            qid: self.qid()?,
            mode: self.u32()?,
            uid: self.u32()?,
            gid: self.u32()?,
            nlink: self.u64()?,
            rdev: self.u64()?,
            size: self.u64()?,
            blksize: self.u64()?,
            blocks: self.u64()?,
            atime_sec: self.u64()?,
            atime_nsec: self.u64()?,
            mtime_sec: self.u64()?,
            mtime_nsec: self.u64()?,
            ctime_sec: self.u64()?,
            ctime_nsec: self.u64()?,
            btime_sec: self.u64()?,
            btime_nsec: self.u64()?,
            gen: self.u64()?,
            data_version: self.u64()?,
        })
    }
    fn setattr(&mut self) -> PResult<SetAttr> {
        Ok(SetAttr {
            valid: self.u32()?,
            mode: self.u32()?,
            uid: self.u32()?,
            gid: self.u32()?,
            size: self.u64()?,
            atime_sec: self.u64()?,
            atime_nsec: self.u64()?,
            mtime_sec: self.u64()?,
            mtime_nsec: self.u64()?,
        })
    }
    fn done(&self) -> PResult<()> {
        if self.pos != self.buf.len() {
            return err("trailing bytes in message");
        }
        Ok(())
    }
}

/// Encode a message into its full wire form (size header included).
/// Single allocation: the size placeholder is patched in place afterwards.
pub fn encode(msg: &Msg) -> Vec<u8> {
    let mut w = Writer::new();
    w.buf.reserve(SIZE_LEN);
    w.u8(msg.type_byte());
    w.u16(msg.tag());
    match msg {
        Msg::TVersion { msize, version, .. } | Msg::RVersion { msize, version, .. } => {
            w.u32(*msize);
            w.str(version);
        }
        Msg::TAuth {
            afid, uname, aname, ..
        } => {
            w.u32(*afid);
            w.str(uname);
            w.str(aname);
        }
        Msg::RAuth { aqid, .. } => w.qid(aqid),
        Msg::TAttach {
            fid,
            afid,
            uname,
            aname,
            n_uname,
            ..
        } => {
            w.u32(*fid);
            w.u32(*afid);
            w.str(uname);
            w.str(aname);
            w.u32(*n_uname);
        }
        Msg::RAttach { qid, .. } => w.qid(qid),
        Msg::RLerror { errno, .. } => w.u32(*errno),
        Msg::TFlush { oldtag, .. } => w.u16(*oldtag),
        Msg::RFlush { .. } => {}
        Msg::TWalk {
            fid, newfid, names, ..
        } => {
            w.u32(*fid);
            w.u32(*newfid);
            w.u16(names.len() as u16);
            for n in names {
                w.str(n);
            }
        }
        Msg::RWalk { qids, .. } => {
            w.u16(qids.len() as u16);
            for q in qids {
                w.qid(q);
            }
        }
        Msg::TLOpen { fid, flags, .. } => {
            w.u32(*fid);
            w.u32(*flags);
        }
        Msg::RLOpen { qid, iounit, .. } | Msg::RLCreate { qid, iounit, .. } => {
            w.qid(qid);
            w.u32(*iounit);
        }
        Msg::TLCreate {
            fid,
            name,
            flags,
            mode,
            gid,
            ..
        } => {
            w.u32(*fid);
            w.str(name);
            w.u32(*flags);
            w.u32(*mode);
            w.u32(*gid);
        }
        Msg::TMkdir {
            fid,
            name,
            mode,
            gid,
            ..
        } => {
            w.u32(*fid);
            w.str(name);
            w.u32(*mode);
            w.u32(*gid);
        }
        Msg::RMkdir { qid, .. } => w.qid(qid),
        Msg::TGetattr { fid, mask, .. } => {
            w.u32(*fid);
            w.u64(*mask);
        }
        Msg::RGetattr { attr, .. } => w.getattr(attr),
        Msg::TSetattr { fid, attr, .. } => {
            w.u32(*fid);
            w.setattr(attr);
        }
        Msg::RSetattr { .. } => {}
        Msg::TRead {
            fid, offset, count, ..
        }
        | Msg::TReaddir {
            fid, offset, count, ..
        } => {
            w.u32(*fid);
            w.u64(*offset);
            w.u32(*count);
        }
        Msg::RRead { data, .. } | Msg::RReaddir { data, .. } => {
            w.u32(data.len() as u32);
            w.bytes(data);
        }
        Msg::TWrite {
            fid, offset, data, ..
        } => {
            w.u32(*fid);
            w.u64(*offset);
            w.u32(data.len() as u32);
            w.bytes(data);
        }
        Msg::RWrite { count, .. } => w.u32(*count),
        Msg::TClunk { fid, .. } | Msg::TRemove { fid, .. } => w.u32(*fid),
        Msg::RClunk { .. } | Msg::RRemove { .. } => {}
    }
    // Single allocation: reserve the size header up front, then patch it.
    let size = (SIZE_LEN + w.buf.len()) as u32;
    let mut out = Vec::with_capacity(SIZE_LEN + w.buf.len());
    out.extend_from_slice(&size.to_le_bytes());
    out.append(&mut w.buf);
    out
}

/// Decode a full wire message (size header already stripped) into a Msg.
pub fn decode(body: &[u8]) -> PResult<Msg> {
    let mut r = Reader::new(body);
    let ty = r.u8()?;
    let tag = r.u16()?;
    let msg = match ty {
        tag::T_VERSION => Msg::TVersion {
            tag,
            msize: r.u32()?,
            version: r.str()?,
        },
        tag::R_VERSION => Msg::RVersion {
            tag,
            msize: r.u32()?,
            version: r.str()?,
        },
        tag::T_AUTH => Msg::TAuth {
            tag,
            afid: r.u32()?,
            uname: r.str()?,
            aname: r.str()?,
        },
        tag::R_AUTH => Msg::RAuth {
            tag,
            aqid: r.qid()?,
        },
        tag::T_ATTACH => Msg::TAttach {
            tag,
            fid: r.u32()?,
            afid: r.u32()?,
            uname: r.str()?,
            aname: r.str()?,
            n_uname: r.u32()?,
        },
        tag::R_ATTACH => Msg::RAttach { tag, qid: r.qid()? },
        tag::R_LERROR => Msg::RLerror {
            tag,
            errno: r.u32()?,
        },
        tag::T_FLUSH => Msg::TFlush {
            tag,
            oldtag: r.u16()?,
        },
        tag::R_FLUSH => Msg::RFlush { tag },
        tag::T_WALK => {
            let fid = r.u32()?;
            let newfid = r.u32()?;
            let nwname = r.u16()? as usize;
            if nwname > MAX_WELEM {
                return err("too many walk elements");
            }
            let mut names = Vec::with_capacity(nwname);
            for _ in 0..nwname {
                names.push(r.str()?);
            }
            Msg::TWalk {
                tag,
                fid,
                newfid,
                names,
            }
        }
        tag::R_WALK => {
            let nwqid = r.u16()? as usize;
            let mut qids = Vec::with_capacity(nwqid);
            for _ in 0..nwqid {
                qids.push(r.qid()?);
            }
            Msg::RWalk { tag, qids }
        }
        tag::T_LOPEN => Msg::TLOpen {
            tag,
            fid: r.u32()?,
            flags: r.u32()?,
        },
        tag::R_LOPEN => Msg::RLOpen {
            tag,
            qid: r.qid()?,
            iounit: r.u32()?,
        },
        tag::T_LCREATE => Msg::TLCreate {
            tag,
            fid: r.u32()?,
            name: r.str()?,
            flags: r.u32()?,
            mode: r.u32()?,
            gid: r.u32()?,
        },
        tag::R_LCREATE => Msg::RLCreate {
            tag,
            qid: r.qid()?,
            iounit: r.u32()?,
        },
        tag::T_MKDIR => Msg::TMkdir {
            tag,
            fid: r.u32()?,
            name: r.str()?,
            mode: r.u32()?,
            gid: r.u32()?,
        },
        tag::R_MKDIR => Msg::RMkdir { tag, qid: r.qid()? },
        tag::T_GETATTR => Msg::TGetattr {
            tag,
            fid: r.u32()?,
            mask: r.u64()?,
        },
        tag::R_GETATTR => Msg::RGetattr {
            tag,
            attr: Box::new(r.getattr()?),
        },
        tag::T_SETATTR => Msg::TSetattr {
            tag,
            fid: r.u32()?,
            attr: Box::new(r.setattr()?),
        },
        tag::R_SETATTR => Msg::RSetattr { tag },
        tag::T_READ => Msg::TRead {
            tag,
            fid: r.u32()?,
            offset: r.u64()?,
            count: r.u32()?,
        },
        tag::R_READ => {
            let count = r.u32()? as usize;
            let data = r.take(count)?.to_vec();
            Msg::RRead { tag, data }
        }
        tag::T_WRITE => {
            let fid = r.u32()?;
            let offset = r.u64()?;
            let count = r.u32()? as usize;
            let data = r.take(count)?.to_vec();
            Msg::TWrite {
                tag,
                fid,
                offset,
                data,
            }
        }
        tag::R_WRITE => Msg::RWrite {
            tag,
            count: r.u32()?,
        },
        tag::T_CLUNK => Msg::TClunk { tag, fid: r.u32()? },
        tag::R_CLUNK => Msg::RClunk { tag },
        tag::T_REMOVE => Msg::TRemove { tag, fid: r.u32()? },
        tag::R_REMOVE => Msg::RRemove { tag },
        tag::T_READDIR => Msg::TReaddir {
            tag,
            fid: r.u32()?,
            offset: r.u64()?,
            count: r.u32()?,
        },
        tag::R_READDIR => {
            let count = r.u32()? as usize;
            let data = r.take(count)?.to_vec();
            Msg::RReaddir { tag, data }
        }
        other => return err(format!("unknown message type {other}")),
    };
    r.done()?;
    Ok(msg)
}

/// A 9P directory entry as encoded inside an Rreaddir payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub qid: Qid,
    pub offset: u64,
    pub ty: u8,
    pub name: String,
}

/// Append one directory entry to `buf` (no per-entry allocation).
pub fn encode_dir_entry_into(buf: &mut Vec<u8>, e: &DirEntry) {
    let mut w = Writer {
        buf: std::mem::take(buf),
    };
    w.qid(&e.qid);
    w.u64(e.offset);
    w.u8(e.ty);
    w.str(&e.name);
    *buf = w.buf;
}

/// Decode directory entries from an Rreaddir payload (used by clients/tests).
pub fn decode_dir_entries(data: &[u8]) -> PResult<Vec<DirEntry>> {
    let mut r = Reader::new(data);
    let mut out = Vec::new();
    while r.pos < r.buf.len() {
        let qid = r.qid()?;
        let offset = r.u64()?;
        let ty = r.u8()?;
        let name = r.str()?;
        out.push(DirEntry {
            qid,
            offset,
            ty,
            name,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(msg: Msg) {
        let wire = encode(&msg);
        let size = u32::from_le_bytes(wire[..SIZE_LEN].try_into().unwrap()) as usize;
        assert_eq!(size, wire.len(), "size header must equal total length");
        let decoded = decode(&wire[SIZE_LEN..]).unwrap();
        assert_eq!(decoded, msg);
    }

    fn sample_getattr() -> GetAttr {
        GetAttr {
            valid: 0x3FF,
            qid: Qid {
                ty: QT_DIR,
                version: 7,
                path: 42,
            },
            mode: MODE_DIR | 0o755,
            uid: 1000,
            gid: 100,
            nlink: 3,
            rdev: 0,
            size: 4096,
            blksize: 4096,
            blocks: 8,
            atime_sec: 1,
            atime_nsec: 2,
            mtime_sec: 3,
            mtime_nsec: 4,
            ctime_sec: 5,
            ctime_nsec: 6,
            btime_sec: 7,
            btime_nsec: 8,
            gen: 9,
            data_version: 10,
        }
    }

    #[test]
    fn roundtrip_all_message_kinds() {
        let qid = Qid {
            ty: QT_DIR,
            version: 7,
            path: 42,
        };
        roundtrip(Msg::TVersion {
            tag: NOTAG,
            msize: 8192,
            version: "9P2000.L".into(),
        });
        roundtrip(Msg::RVersion {
            tag: NOTAG,
            msize: 8192,
            version: "9P2000.L".into(),
        });
        roundtrip(Msg::TAttach {
            tag: 0,
            fid: 1,
            afid: NOFID,
            uname: "lou".into(),
            aname: "".into(),
            n_uname: 1000,
        });
        roundtrip(Msg::RAttach { tag: 0, qid });
        roundtrip(Msg::RLerror {
            tag: 5,
            errno: crate::p9fs::errno::ENOENT,
        });
        roundtrip(Msg::TFlush { tag: 9, oldtag: 3 });
        roundtrip(Msg::RFlush { tag: 9 });
        roundtrip(Msg::TWalk {
            tag: 1,
            fid: 0,
            newfid: 2,
            names: vec!["a".into(), "b".into()],
        });
        roundtrip(Msg::RWalk {
            tag: 1,
            qids: vec![qid, qid],
        });
        roundtrip(Msg::TLOpen {
            tag: 2,
            fid: 2,
            flags: oflag::O_RDWR | oflag::O_TRUNC,
        });
        roundtrip(Msg::RLOpen {
            tag: 2,
            qid,
            iounit: 8168,
        });
        roundtrip(Msg::TLCreate {
            tag: 3,
            fid: 0,
            name: "new".into(),
            flags: oflag::O_RDWR | oflag::O_CREAT,
            mode: 0o644,
            gid: 100,
        });
        roundtrip(Msg::RLCreate {
            tag: 3,
            qid,
            iounit: 0,
        });
        roundtrip(Msg::TMkdir {
            tag: 5,
            fid: 0,
            name: "dir".into(),
            mode: 0o755,
            gid: 0,
        });
        roundtrip(Msg::RMkdir { tag: 5, qid });
        roundtrip(Msg::TGetattr {
            tag: 4,
            fid: 0,
            mask: 0x3FFF_FFFF_FFFF_FFFF,
        });
        roundtrip(Msg::RGetattr {
            tag: 4,
            attr: Box::new(sample_getattr()),
        });
        roundtrip(Msg::TSetattr {
            tag: 5,
            fid: 0,
            attr: Box::new(SetAttr {
                valid: setattr_valid::MODE | setattr_valid::SIZE,
                mode: 0o600,
                size: 0,
                ..Default::default()
            }),
        });
        roundtrip(Msg::RSetattr { tag: 5 });
        roundtrip(Msg::TRead {
            tag: 6,
            fid: 2,
            offset: 16,
            count: 100,
        });
        roundtrip(Msg::RRead {
            tag: 6,
            data: b"hello".to_vec(),
        });
        roundtrip(Msg::TWrite {
            tag: 7,
            fid: 2,
            offset: 0,
            data: b"xyz".to_vec(),
        });
        roundtrip(Msg::RWrite { tag: 7, count: 3 });
        roundtrip(Msg::TClunk { tag: 8, fid: 2 });
        roundtrip(Msg::RClunk { tag: 8 });
        roundtrip(Msg::TRemove { tag: 9, fid: 2 });
        roundtrip(Msg::RRemove { tag: 9 });
        roundtrip(Msg::TReaddir {
            tag: 10,
            fid: 0,
            offset: 0,
            count: 4096,
        });
        roundtrip(Msg::RReaddir {
            tag: 10,
            data: b"...".to_vec(),
        });
        roundtrip(Msg::TAuth {
            tag: 1,
            afid: 5,
            uname: "u".into(),
            aname: "".into(),
        });
        roundtrip(Msg::RAuth { tag: 1, aqid: qid });
    }

    #[test]
    fn getattr_wire_size_is_153() {
        let mut w = Writer::new();
        w.getattr(&sample_getattr());
        assert_eq!(w.buf.len(), GETATTR_LEN);
    }

    #[test]
    fn dir_entries_roundtrip() {
        let entries = vec![
            DirEntry {
                qid: Qid {
                    ty: QT_DIR,
                    version: 1,
                    path: 9,
                },
                offset: 1,
                ty: QT_DIR,
                name: "sub".into(),
            },
            DirEntry {
                qid: Qid {
                    ty: 0,
                    version: 2,
                    path: 10,
                },
                offset: 2,
                ty: 0,
                name: "f.txt".into(),
            },
        ];
        let mut enc = Vec::new();
        for e in &entries {
            encode_dir_entry_into(&mut enc, e);
        }
        assert_eq!(decode_dir_entries(&enc).unwrap(), entries);
    }

    #[test]
    fn decode_rejects_truncated_unknown_and_oversized_walk() {
        // TRead needs fid[4] offset[8] count[4]; 5 bytes is truncated
        assert!(decode(&[tag::T_READ, 0, 0, 1, 0]).is_err());
        assert!(decode(&[199, 0, 0]).is_err());
        // trailing garbage
        let mut wire = encode(&Msg::RClunk { tag: 1 });
        wire.push(0);
        assert!(decode(&wire[SIZE_LEN..]).is_err());
        // nwname = MAX_WELEM + 1 = 17 is rejected
        assert!(decode(&[tag::T_WALK, 0, 0, 0, 0, 0, 0, 0, 17, 0]).is_err());
    }

    #[test]
    fn msg_size_bounds_are_shared() {
        assert!(check_msg_size(3).is_err());
        assert!(check_msg_size(MSG_HEADER_LEN as u32).is_ok());
        assert!(check_msg_size(MAX_MSG_SIZE).is_ok());
        assert!(check_msg_size(MAX_MSG_SIZE + 1).is_err());
    }
}
