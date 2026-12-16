//! WASI `wasi_snapshot_preview1` host layer: an ops table keyed by import name

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::binary::ValType;
use crate::interp::{Instance, Val};
use crate::Error;

/// The preview1 import module name.
pub const P1_MODULE: &str = "wasi_snapshot_preview1";

/// The moos-specific import module name (framebuffer).
pub const MOOS_MODULE: &str = "moos";

/// WASI errno values (subset we emit). The numbering is the shared WASI
/// errno list: preview1 and preview2 use the same values.
pub mod errno {
    pub const SUCCESS: u32 = 0;
    pub const ACCES: u32 = 2; // EACCES
    pub const BADF: u32 = 8; // EBADF: bad fd
    pub const EXIST: u32 = 20; // EEXIST
    pub const FAULT: u32 = 21; // EFAULT: bad guest pointer
    pub const INVAL: u32 = 28; // EINVAL
    pub const IO: u32 = 29; // EIO
    pub const ISDIR: u32 = 31; // EISDIR
    pub const NOENT: u32 = 44; // ENOENT: no such file
    pub const NOMEM: u32 = 48; // ENOMEM
    pub const NOSPC: u32 = 51; // ENOSPC
    pub const NOSYS: u32 = 52; // ENOSYS: unsupported op
    pub const NOTDIR: u32 = 54; // ENOTDIR
    pub const NOTEMPTY: u32 = 55; // ENOTEMPTY
    pub const XDEV: u32 = 76; // EXDEV
}

/// wasip2 `filetype` values (the `filetype` byte of a filestat and the
/// `d_type` byte of a dirent).
pub mod filetype {
    pub const UNKNOWN: u8 = 0;
    pub const BLOCK_DEVICE: u8 = 1;
    pub const CHARACTER_DEVICE: u8 = 2;
    /// cbindgen:ignore
    pub const DIRECTORY: u8 = 3;
    pub const FIFO: u8 = 4;
    pub const SOCKET: u8 = 5;
    pub const SYMBOLIC_LINK: u8 = 6;
    pub const REGULAR_FILE: u8 = 7;
}

/// Byte size of a wasip2 `filestat` in guest memory.
pub const FILESTAT_SIZE: usize = 64;

/// wasip2 `wasi:io/poll` wire layout: byte size and little-endian field
/// offsets of one `subscription` and one `event` in guest memory. The
/// kernel C glue mirrors these (kernel/wasm.cc).
pub mod poll {
    /// subscription: u64 userdata, u8 kind, pad, 32-byte union
    pub const SUB_SIZE: usize = 48;
    /// event: u64 userdata, u16 error, u8 kind, pad, 16-byte fd_readwrite
    pub const EVENT_SIZE: usize = 32;
    pub const KIND_CLOCK: u8 = 0;
    pub const KIND_FD_READ: u8 = 1;
    pub const KIND_FD_WRITE: u8 = 2;
    /// subscription flags (clock): bit 0 = timeout is absolute
    pub const FLAG_CLOCK_ABSTIME: u16 = 1;
    /// event fd_readwrite flags: bit 0 = hangup
    pub const FLAG_FD_HANGUP: u16 = 1;
    pub const SUB_USERDATA: usize = 0;
    pub const SUB_KIND: usize = 8;
    /// clock: clock-id u32 @16, timeout u64 @24, precision u64 @32, flags u16 @40
    pub const SUB_CLOCK_ID: usize = 16;
    pub const SUB_TIMEOUT: usize = 24;
    pub const SUB_PRECISION: usize = 32;
    pub const SUB_FLAGS: usize = 40;
    /// fd_read/fd_write: fd u32 @16
    pub const SUB_FD: usize = 16;
    pub const EVENT_USERDATA: usize = 0;
    pub const EVENT_ERROR: usize = 8;
    pub const EVENT_KIND: usize = 10;
    pub const EVENT_NBYTES: usize = 16;
    pub const EVENT_FLAGS: usize = 24;
    /// cap on subscriptions per poll-oneoff call (the kernel poll path has
    /// the same cap, MOOSK_KPOLL_MAX_ENTS in kernel/syscall.hh)
    pub const MAX_SUBS: u32 = 64;
}

/// Read a little-endian u64 at `off` inside one subscription/event blob.
pub(crate) fn poll_rd_u64(b: &[u8], off: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[off..off + 8]);
    u64::from_le_bytes(a)
}

/// Read a little-endian u32 at `off` inside one subscription/event blob.
pub(crate) fn poll_rd_u32(b: &[u8], off: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&b[off..off + 4]);
    u32::from_le_bytes(a)
}

/// Read a little-endian u16 at `off` inside one subscription/event blob.
pub(crate) fn poll_rd_u16(b: &[u8], off: usize) -> u16 {
    let mut a = [0u8; 2];
    a.copy_from_slice(&b[off..off + 2]);
    u16::from_le_bytes(a)
}

/// Write a little-endian u64 at `off` inside one subscription/event blob.
pub(crate) fn poll_wr_u64(b: &mut [u8], off: usize, v: u64) {
    b[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

/// Write a little-endian u32 at `off` inside one subscription/event blob.
pub(crate) fn poll_wr_u32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// Write a little-endian u16 at `off` inside one subscription/event blob.
pub(crate) fn poll_wr_u16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

/// wasip2 `filestat`: dev/ino/nlink/size/atim/mtim/ctim are u64, filetype
/// is a u8 at offset 16 (7 bytes padding follow), so the struct is exactly
/// the 64-byte guest-memory layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filestat {
    pub dev: u64,
    pub ino: u64,
    pub filetype: u8,
    pub nlink: u64,
    pub size: u64,
    pub atim: u64,
    pub mtim: u64,
    pub ctim: u64,
}

impl Filestat {
    /// The 64-byte little-endian guest-memory encoding (wasip2 layout).
    pub fn to_bytes(&self) -> [u8; FILESTAT_SIZE] {
        let mut b = [0u8; FILESTAT_SIZE];
        b[0..8].copy_from_slice(&self.dev.to_le_bytes());
        b[8..16].copy_from_slice(&self.ino.to_le_bytes());
        b[16] = self.filetype;
        b[24..32].copy_from_slice(&self.nlink.to_le_bytes());
        b[32..40].copy_from_slice(&self.size.to_le_bytes());
        b[40..48].copy_from_slice(&self.atim.to_le_bytes());
        b[48..56].copy_from_slice(&self.mtim.to_le_bytes());
        b[56..64].copy_from_slice(&self.ctim.to_le_bytes());
        b
    }
}

/// One preview1 host function, looked up by import name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WASIOp {
    ProcExit,
    FdWrite,
    FdRead,
    FdClose,
    FdSeek,
    ClockTimeGet,
    RandomGet,
    ArgsGet,
    ArgsSizesGet,
    EnvironGet,
    EnvironSizesGet,
    /// known module, unknown function: ENOSYS
    Enosys,
}

/// The ops table: import name -> op.
static OPS: &[(&str, WASIOp)] = &[
    ("proc_exit", WASIOp::ProcExit),
    ("fd_write", WASIOp::FdWrite),
    ("fd_read", WASIOp::FdRead),
    ("fd_close", WASIOp::FdClose),
    ("fd_seek", WASIOp::FdSeek),
    ("clock_time_get", WASIOp::ClockTimeGet),
    ("random_get", WASIOp::RandomGet),
    ("args_get", WASIOp::ArgsGet),
    ("args_sizes_get", WASIOp::ArgsSizesGet),
    ("environ_get", WASIOp::EnvironGet),
    ("environ_sizes_get", WASIOp::EnvironSizesGet),
];

pub fn wasi_op(name: &str) -> WASIOp {
    OPS.iter()
        .find(|(n, _)| *n == name)
        .map(|(_, op)| *op)
        .unwrap_or(WASIOp::Enosys)
}

/// preview1 signature (params, results) of each op. Import declarations are
/// checked against this at link time so a host call can never pop the wrong
/// types (the pop helpers would otherwise hit unreachable!).
pub fn wasi_signature(op: WASIOp) -> (&'static [ValType], &'static [ValType]) {
    use ValType::*;
    match op {
        WASIOp::ProcExit => (&[I32], &[]),
        WASIOp::FdWrite | WASIOp::FdRead => (&[I32, I32, I32, I32], &[I32]),
        WASIOp::FdClose => (&[I32], &[I32]),
        WASIOp::FdSeek => (&[I32, I64, I32, I32], &[I32]),
        WASIOp::ClockTimeGet => (&[I32, I64, I32], &[I32]),
        WASIOp::RandomGet
        | WASIOp::ArgsGet
        | WASIOp::ArgsSizesGet
        | WASIOp::EnvironGet
        | WASIOp::EnvironSizesGet => (&[I32, I32], &[I32]),
        WASIOp::Enosys => (&[], &[I32]),
    }
}

/// One `moos.*` host function, looked up by import name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoosOp {
    FbMap,
    FbFlush,
    FbDims,
    /// known module, unknown function: ENOSYS
    Enosys,
}

static MOOS_OPS: &[(&str, MoosOp)] = &[
    ("fb_map", MoosOp::FbMap),
    ("fb_flush", MoosOp::FbFlush),
    ("fb_dims", MoosOp::FbDims),
];

pub fn moos_op(name: &str) -> MoosOp {
    MOOS_OPS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, op)| *op)
        .unwrap_or(MoosOp::Enosys)
}

/// Signature of each `moos.*` op (see [`wasi_signature`]).
pub fn moos_signature(op: MoosOp) -> (&'static [ValType], &'static [ValType]) {
    use ValType::*;
    match op {
        MoosOp::FbMap | MoosOp::FbFlush => (&[], &[I32]),
        MoosOp::FbDims => (&[], &[I64]),
        MoosOp::Enosys => (&[], &[I32]),
    }
}

/// Embedder-provided IO/syscall backend for the WASI host calls.
pub trait WASIBackend {
    /// Write `buf` to `fd`; returns an errno (0 = ok).
    fn write(&mut self, fd: u32, buf: &[u8]) -> u32;
    /// Read into `buf` from `fd`; `Ok(n)` = n bytes read (0 = EOF),
    /// `Err(errno)` = failure.
    fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<u32, u32>;
    fn close(&mut self, fd: u32) -> u32;
    /// Seek; on success stores the new offset and returns 0.
    fn seek(&mut self, fd: u32, offset: i64, whence: u8, new_offset: &mut u64) -> u32;
    /// Nanoseconds since the epoch for `clock_id` (0 = realtime).
    fn now_nanos(&mut self, clock_id: u32) -> u64;
    fn random(&mut self, buf: &mut [u8]);
    fn args(&self) -> Vec<Vec<u8>>;
    fn environ(&self) -> Vec<Vec<u8>>;
    /// preview2 `wasi:filesystem` path-open (pragmatic subset): open `path`
    /// relative to the preopen `dir_fd` (or absolute) with the wasip2
    /// `oflags` bitmask and the `rights_base` capability bitmask (only the
    /// fd-read/fd-write bits are honored). `Ok(new fd)` or `Err(errno)`.
    /// Default: ENOSYS.
    fn path_open(
        &mut self,
        dir_fd: u32,
        path: &[u8],
        oflags: u32,
        rights_base: u64,
        fdflags: u32,
    ) -> Result<u32, u32> {
        let _ = (dir_fd, path, oflags, rights_base, fdflags);
        Err(errno::NOSYS)
    }
    /// preview2 fd-readdir: one entry at `cookie` on the directory `fd`.
    /// `Ok(Some((next_cookie, filetype, name)))`, `Ok(None)` = end of
    /// directory, `Err(errno)`. Default: ENOSYS.
    fn readdir(&mut self, fd: u32, cookie: u64) -> Result<Option<(u64, u8, Vec<u8>)>, u32> {
        let _ = (fd, cookie);
        Err(errno::NOSYS)
    }
    /// preview2 fd-filestat-get. Default: ENOSYS.
    fn fd_filestat_get(&mut self, fd: u32) -> Result<Filestat, u32> {
        let _ = fd;
        Err(errno::NOSYS)
    }
    /// preview2 path-filestat-get (`flags` bit 0 = symlink-follow; there are
    /// no symlinks in this surface, so it is ignored). Default: ENOSYS.
    fn path_filestat_get(&mut self, dir_fd: u32, flags: u32, path: &[u8]) -> Result<Filestat, u32> {
        let _ = (dir_fd, flags, path);
        Err(errno::NOSYS)
    }
    /// preview2 path-create-directory. Default: ENOSYS.
    fn path_create_directory(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let _ = (dir_fd, path);
        Err(errno::NOSYS)
    }
    /// preview2 path-unlink-file. Default: ENOSYS.
    fn path_unlink_file(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let _ = (dir_fd, path);
        Err(errno::NOSYS)
    }
    /// preview2 path-remove-directory. Default: ENOSYS.
    fn path_remove_directory(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let _ = (dir_fd, path);
        Err(errno::NOSYS)
    }
    /// preview2 path-rename. Default: ENOSYS.
    fn path_rename(
        &mut self,
        old_dir_fd: u32,
        old_path: &[u8],
        new_dir_fd: u32,
        new_path: &[u8],
    ) -> Result<(), u32> {
        let _ = (old_dir_fd, old_path, new_dir_fd, new_path);
        Err(errno::NOSYS)
    }
    /// wasip2 `wasi:io/poll` poll-oneoff: `subs` holds `n * poll::SUB_SIZE`
    /// canonical subscription bytes (see [`poll`]); returns the ready events
    /// as `m * poll::EVENT_SIZE` bytes (m >= 1, at most n). Default: ENOSYS.
    fn poll_oneoff(&mut self, subs: &[u8]) -> Result<Vec<u8>, u32> {
        let _ = subs;
        Err(errno::NOSYS)
    }
    /// wasip2 `wasi:sockets` TCP surface (pragmatic fd-based; the ops live
    /// in wasi2.rs, the kernel routes socket fds through fd-read/fd-write/
    /// fd-close). Defaults: ENOSYS.
    /// Create an unconnected TCP socket; `family` is the wasip2 address-family
    /// (0 = unspecified, 1 = ipv4, 2 = ipv6 — only ipv4 exists here).
    /// `Ok(new fd)`.
    fn sock_tcp_create(&mut self, family: u32) -> Result<u32, u32> {
        let _ = family;
        Err(errno::NOSYS)
    }
    /// Connect socket `fd` to `addr` (4 raw IPv4 octets or a dotted quad)
    /// port `port`; blocks until established or failed.
    fn sock_tcp_connect(&mut self, fd: u32, addr: &[u8], port: u16) -> Result<(), u32> {
        let _ = (fd, addr, port);
        Err(errno::NOSYS)
    }
    /// Listen on `port` (backlog ignored: one connection per listen socket).
    fn sock_tcp_listen(&mut self, fd: u32, port: u16, backlog: u32) -> Result<(), u32> {
        let _ = (fd, port, backlog);
        Err(errno::NOSYS)
    }
    /// Accept on listening socket `fd`; blocks until a connection arrives.
    /// `Ok(new fd)`.
    fn sock_tcp_accept(&mut self, fd: u32) -> Result<u32, u32> {
        let _ = fd;
        Err(errno::NOSYS)
    }
    /// Framebuffer size in bytes (0 = no framebuffer). Default: none.
    fn fb_size(&self) -> u32 {
        0
    }
    /// Framebuffer dimensions packed as `(width << 32) | height`.
    fn fb_dims(&self) -> u64 {
        0
    }
    /// Push a frame (`fb_size` bytes, copied out of the wasm linear memory
    /// at the offset returned by fb_map) to the display; wasi-style errno.
    fn fb_flush(&mut self, _src: &[u8]) -> u32 {
        errno::NOSYS
    }
}

/// Shared backend handle (the store owns one; each WASI import clones the Rc).
pub type SharedBackend = Rc<RefCell<dyn WASIBackend>>;

// guest memory helpers: bad pointer -> EFAULT, never a trap

pub(crate) fn mem_slice(inst: &Instance, addr: u32, len: u32) -> Option<Vec<u8>> {
    let mem = inst.mems.borrow().first()?.clone();
    let mem = mem.borrow();
    let end = addr as u64 + len as u64;
    if end > mem.data.len() as u64 {
        return None;
    }
    Some(mem.data[addr as usize..end as usize].to_vec())
}

pub(crate) fn mem_write(inst: &Instance, addr: u32, bytes: &[u8]) -> bool {
    let mem = match inst.mems.borrow().first() {
        Some(m) => m.clone(),
        None => return false,
    };
    let mut mem = mem.borrow_mut();
    let end = addr as u64 + bytes.len() as u64;
    if end > mem.data.len() as u64 {
        return false;
    }
    mem.data[addr as usize..end as usize].copy_from_slice(bytes);
    true
}

/// iovec entry layout in guest memory: `{base: u32, len: u32}`.
pub(crate) const IOVEC_STRIDE: u32 = 8;
pub(crate) const IOVEC_LEN_OFF: u32 = 4;
/// guest pointer size (wasm32).
pub(crate) const PTR_SIZE: u32 = 4;

pub(crate) fn rd_u32(inst: &Instance, addr: u32) -> Option<u32> {
    let b = mem_slice(inst, addr, 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Read iovec entry `i`; None = out of bounds (-> EFAULT). Address math
/// wraps at 2^32 like a wasm i32 address (never an overflow panic).
pub(crate) fn rd_iovec(inst: &Instance, iovs: u32, i: u32) -> Option<(u32, u32)> {
    let at = iovs.wrapping_add(i.wrapping_mul(IOVEC_STRIDE));
    let base = rd_u32(inst, at)?;
    let len = rd_u32(inst, at.wrapping_add(IOVEC_LEN_OFF))?;
    Some((base, len))
}

pub(crate) fn wr_u32(inst: &Instance, addr: u32, v: u32) -> bool {
    mem_write(inst, addr, &v.to_le_bytes())
}

pub(crate) fn wr_u64(inst: &Instance, addr: u32, v: u64) -> bool {
    mem_write(inst, addr, &v.to_le_bytes())
}

/// Byte length of mems[0] (0 when the instance has no memory).
pub(crate) fn mem_len(inst: &Instance) -> u64 {
    match inst.mems.borrow().first() {
        Some(m) => m.borrow().data.len() as u64,
        None => 0,
    }
}

/// In-bounds check for a guest buffer; false = EFAULT. Checked BEFORE any
/// scratch allocation sized by the guest-supplied length.
pub(crate) fn buf_in_bounds(inst: &Instance, addr: u32, len: u32) -> bool {
    addr as u64 + len as u64 <= mem_len(inst)
}

pub(crate) fn pop_i32(stack: &mut crate::interp::Stack) -> i32 {
    match stack.pop() {
        Some(Val::I32(v)) => v,
        _ => unreachable!("validated wasi signature"),
    }
}

pub(crate) fn pop_i64(stack: &mut crate::interp::Stack) -> i64 {
    match stack.pop() {
        Some(Val::I64(v)) => v,
        _ => unreachable!("validated wasi signature"),
    }
}

pub(crate) fn push_i32(stack: &mut crate::interp::Stack, v: i32) {
    stack.push(Val::I32(v));
}

/// Pop the fd_write/fd_read args (signature order fd, iovs, niov, outp).
pub(crate) fn pop_io_args(stack: &mut crate::interp::Stack) -> (u32, u32, u32, u32) {
    let outp = pop_i32(stack) as u32;
    let niov = pop_i32(stack) as u32;
    let iovs = pop_i32(stack) as u32;
    let fd = pop_i32(stack) as u32;
    (fd, iovs, niov, outp)
}

/// Push an errno result, mapping a failed nwritten store to EFAULT.
pub(crate) fn push_io_errno(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    outp: u32,
    total: u32,
    e: u32,
) {
    use errno::{FAULT, SUCCESS};
    if e == SUCCESS && !wr_u32(inst, outp, total) {
        push_i32(stack, FAULT as i32);
        return;
    }
    push_i32(stack, e as i32);
}

/// Write (count, byte size incl. NULs) of a string table; false = EFAULT.
pub(crate) fn write_str_table_sizes(
    inst: &Instance,
    countp: u32,
    bufszp: u32,
    strs: &[Vec<u8>],
) -> bool {
    let n = strs.len() as u32;
    let bytes: u32 = strs.iter().map(|s| s.len() as u32 + 1).sum();
    wr_u32(inst, countp, n) && wr_u32(inst, bufszp, bytes)
}

/// Write an argv-style string table: u32 pointers at `argv`, then the
/// NUL-terminated strings at `bufp`. false = EFAULT.
pub(crate) fn write_str_table(inst: &Instance, bufp: u32, argv: u32, strs: &[Vec<u8>]) -> bool {
    let mut off = bufp;
    for (i, s) in strs.iter().enumerate() {
        if !wr_u32(
            inst,
            argv.wrapping_add((i as u32).wrapping_mul(PTR_SIZE)),
            off,
        ) {
            return false;
        }
        if !mem_write(inst, off, s) || !mem_write(inst, off.wrapping_add(s.len() as u32), &[0]) {
            return false;
        }
        off = off.wrapping_add(s.len() as u32 + 1);
    }
    true
}

// The individual host-call bodies are shared with the preview2 layer
// (wasi2.rs): both previews pop/push the same wire shapes for the fd and
// string-table ops, so the logic lives here once, pub(crate).

pub(crate) fn fd_write(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) {
    use errno::*;
    let (fd, iovs, niov, outp) = pop_io_args(stack);
    let mut total: u32 = 0;
    let mut err = SUCCESS;
    for i in 0..niov {
        let Some((base, len)) = rd_iovec(inst, iovs, i) else {
            err = FAULT;
            break;
        };
        if len == 0 {
            continue;
        }
        let Some(buf) = mem_slice(inst, base, len) else {
            err = FAULT;
            break;
        };
        err = be.write(fd, &buf);
        if err != SUCCESS {
            break;
        }
        total = total.wrapping_add(len);
    }
    push_io_errno(inst, stack, outp, total, err);
}

pub(crate) fn fd_read(inst: &Instance, stack: &mut crate::interp::Stack, be: &mut dyn WASIBackend) {
    use errno::*;
    let (fd, iovs, niov, outp) = pop_io_args(stack);
    let mut total: u32 = 0;
    let mut err = SUCCESS;
    for i in 0..niov {
        let Some((base, len)) = rd_iovec(inst, iovs, i) else {
            err = FAULT;
            break;
        };
        if len == 0 {
            continue;
        }
        if !buf_in_bounds(inst, base, len) {
            err = FAULT;
            break;
        }
        let mut buf = alloc::vec![0u8; len as usize];
        let n = match be.read(fd, &mut buf) {
            Ok(n) => n.min(len),
            Err(e) => {
                err = e;
                break;
            }
        };
        // only the bytes actually read land in guest memory
        if !mem_write(inst, base, &buf[..n as usize]) {
            err = FAULT;
            break;
        }
        total = total.wrapping_add(n);
    }
    push_io_errno(inst, stack, outp, total, err);
}

pub(crate) fn fd_close(stack: &mut crate::interp::Stack, be: &mut dyn WASIBackend) {
    let fd = pop_i32(stack) as u32;
    push_i32(stack, be.close(fd) as i32);
}

pub(crate) fn fd_seek(inst: &Instance, stack: &mut crate::interp::Stack, be: &mut dyn WASIBackend) {
    use errno::*;
    let newp = pop_i32(stack) as u32;
    let whence = pop_i32(stack) as u8;
    let offset = pop_i64(stack); // fd_seek's offset param is i64
    let fd = pop_i32(stack) as u32;
    let mut new_offset: u64 = 0;
    let e = be.seek(fd, offset, whence, &mut new_offset);
    if e == SUCCESS && !wr_u64(inst, newp, new_offset) {
        push_i32(stack, FAULT as i32);
        return;
    }
    push_i32(stack, e as i32);
}

pub(crate) fn clock_time_get(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) {
    use errno::*;
    let timep = pop_i32(stack) as u32;
    let _precision = pop_i64(stack); /* i64 in wasi preview1 */
    let clock_id = pop_i32(stack) as u32;
    let nanos = be.now_nanos(clock_id);
    if !wr_u64(inst, timep, nanos) {
        push_i32(stack, FAULT as i32);
        return;
    }
    push_i32(stack, SUCCESS as i32);
}

pub(crate) fn random_get(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) {
    use errno::*;
    let len = pop_i32(stack) as u32;
    let ptr = pop_i32(stack) as u32;
    if !buf_in_bounds(inst, ptr, len) {
        push_i32(stack, FAULT as i32);
        return;
    }
    let mut buf = alloc::vec![0u8; len as usize];
    be.random(&mut buf);
    if !mem_write(inst, ptr, &buf) {
        push_i32(stack, FAULT as i32);
        return;
    }
    push_i32(stack, SUCCESS as i32);
}

pub(crate) fn args_sizes_get(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) {
    use errno::*;
    let bufsz = pop_i32(stack) as u32;
    let argc = pop_i32(stack) as u32;
    let ok = write_str_table_sizes(inst, argc, bufsz, &be.args());
    push_i32(stack, if ok { SUCCESS as i32 } else { FAULT as i32 });
}

pub(crate) fn args_get(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) {
    use errno::*;
    let bufp = pop_i32(stack) as u32;
    let argv = pop_i32(stack) as u32;
    let ok = write_str_table(inst, bufp, argv, &be.args());
    push_i32(stack, if ok { SUCCESS as i32 } else { FAULT as i32 });
}

pub(crate) fn environ_sizes_get(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) {
    use errno::*;
    let bufsz = pop_i32(stack) as u32;
    let count = pop_i32(stack) as u32;
    let ok = write_str_table_sizes(inst, count, bufsz, &be.environ());
    push_i32(stack, if ok { SUCCESS as i32 } else { FAULT as i32 });
}

pub(crate) fn environ_get(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) {
    use errno::*;
    let bufp = pop_i32(stack) as u32;
    let argv = pop_i32(stack) as u32;
    let ok = write_str_table(inst, bufp, argv, &be.environ());
    push_i32(stack, if ok { SUCCESS as i32 } else { FAULT as i32 });
}

/// One preview1 host call: pop args (signature order), push results;
/// `proc_exit` unwinds with [`Error::Exit`].
pub fn call(
    op: WASIOp,
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) -> Result<(), Error> {
    match op {
        WASIOp::ProcExit => {
            let code = pop_i32(stack);
            return Err(Error::Exit(code as u32));
        }
        WASIOp::FdWrite => fd_write(inst, stack, be),
        WASIOp::FdRead => fd_read(inst, stack, be),
        WASIOp::FdClose => fd_close(stack, be),
        WASIOp::FdSeek => fd_seek(inst, stack, be),
        WASIOp::ClockTimeGet => clock_time_get(inst, stack, be),
        WASIOp::RandomGet => random_get(inst, stack, be),
        WASIOp::ArgsSizesGet => args_sizes_get(inst, stack, be),
        WASIOp::ArgsGet => args_get(inst, stack, be),
        WASIOp::EnvironSizesGet => environ_sizes_get(inst, stack, be),
        WASIOp::EnvironGet => environ_get(inst, stack, be),
        WASIOp::Enosys => push_i32(stack, errno::NOSYS as i32),
    }
    Ok(())
}

/// `moos.*` host calls. `fb_map() -> i32` grows the linear memory by the fb
/// size and returns the byte offset the framebuffer region starts at (the
/// guest then writes pixels with plain stores); `fb_flush() -> i32` copies
/// that region out of the memory and pushes it to the display. -1/ENOSYS
/// when the backend has no framebuffer.
pub fn moos_call(
    op: MoosOp,
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) -> Result<(), Error> {
    use errno::*;
    match op {
        MoosOp::FbMap => {
            let fb = be.fb_size();
            let mut off = -1i32;
            if fb != 0 {
                let pages = fb.div_ceil(crate::interp::PAGE_SIZE as u32);
                if let Some(m) = inst.mems.borrow().first() {
                    let m = m.clone();
                    let old_pages = m.borrow_mut().grow(pages);
                    if old_pages >= 0 {
                        off = old_pages * crate::interp::PAGE_SIZE as i32;
                        inst.fb_off.set(off as u32);
                    }
                }
            }
            push_i32(stack, off);
        }
        MoosOp::FbFlush => {
            let off = inst.fb_off.get();
            let fb = be.fb_size();
            // borrow the fb region in place — copying it would need a
            // fb-sized scratch allocation
            let mem = inst.mems.borrow().first().cloned();
            let e = match (mem, off, fb) {
                (Some(m), off, fb)
                    if off != crate::interp::FB_NONE
                        && fb != 0
                        && (off as u64 + fb as u64) <= m.borrow().data.len() as u64 =>
                {
                    let m = m.borrow();
                    be.fb_flush(&m.data[off as usize..(off + fb) as usize])
                }
                _ => NOSYS,
            };
            push_i32(stack, e as i32);
        }
        MoosOp::FbDims => {
            let d = be.fb_dims();
            stack.push(Val::I64(d as i64));
        }
        MoosOp::Enosys => {
            push_i32(stack, NOSYS as i32);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interp::{Stack, Store};
    use alloc::vec;
    use alloc::vec::Vec;

    /// `(module (memory 1))` — enough to back the guest-memory helpers.
    const MEM_MODULE: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + version
        0x05, 0x03, 0x01, 0x00, 0x01, // memory section: 1 memory, min 1 page
    ];

    struct Mock {
        written: Vec<u8>,
        read_data: Vec<u8>,
    }

    impl WASIBackend for Mock {
        fn write(&mut self, fd: u32, buf: &[u8]) -> u32 {
            assert_eq!(fd, 1);
            self.written.extend_from_slice(buf);
            errno::SUCCESS
        }
        fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<u32, u32> {
            if fd != 0 {
                return Err(errno::BADF);
            }
            let n = self.read_data.len().min(buf.len());
            buf[..n].copy_from_slice(&self.read_data[..n]);
            Ok(n as u32)
        }
        fn close(&mut self, _fd: u32) -> u32 {
            errno::SUCCESS
        }
        fn seek(&mut self, _fd: u32, _off: i64, _whence: u8, new: &mut u64) -> u32 {
            *new = 99;
            errno::NOSYS
        }
        fn now_nanos(&mut self, _clock: u32) -> u64 {
            123
        }
        fn random(&mut self, buf: &mut [u8]) {
            buf.fill(0xAB);
        }
        fn args(&self) -> Vec<Vec<u8>> {
            vec![b"prog".to_vec(), b"--x".to_vec()]
        }
        fn environ(&self) -> Vec<Vec<u8>> {
            vec![b"A=1".to_vec()]
        }
    }

    fn mem_instance() -> Rc<crate::interp::Instance> {
        let mut store = Store::new();
        store.load_module("m", MEM_MODULE).unwrap();
        store.get_instance("m").unwrap().clone()
    }

    /// Run one host call with `args` pushed in signature order; returns
    /// (result values, error).
    fn run(
        op: WASIOp,
        inst: &Instance,
        args: &[Val],
        be: &mut Mock,
    ) -> (Vec<Val>, Result<(), Error>) {
        let mut st = Stack::new();
        for a in args {
            st.push(*a);
        }
        let r = call(op, inst, &mut st, be);
        let mut out = Vec::new();
        while let Some(v) = st.pop() {
            out.push(v);
        }
        out.reverse();
        (out, r)
    }

    fn i32v(x: i32) -> Val {
        Val::I32(x)
    }

    fn setup_iovec(inst: &Instance, iovs: u32, base: u32, len: u32) {
        assert!(wr_u32(inst, iovs, base));
        assert!(wr_u32(inst, iovs + 4, len));
    }

    #[test]
    fn fd_write_reports_nwritten() {
        let inst = mem_instance();
        let mut be = Mock {
            written: Vec::new(),
            read_data: Vec::new(),
        };
        // iovec (64, 3) at 0, "hi!" at 64
        setup_iovec(&inst, 0, 64, 3);
        assert!(mem_write(&inst, 64, b"hi!"));
        let (res, r) = run(
            WASIOp::FdWrite,
            &inst,
            &[i32v(1), i32v(0), i32v(1), i32v(16)],
            &mut be,
        );
        assert!(r.is_ok());
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(be.written, b"hi!");
        assert_eq!(rd_u32(&inst, 16), Some(3));
    }

    #[test]
    fn fd_write_eovec_oob_is_efault() {
        let inst = mem_instance();
        let mut be = Mock {
            written: Vec::new(),
            read_data: Vec::new(),
        };
        // iovec itself past the end of memory
        let (res, r) = run(
            WASIOp::FdWrite,
            &inst,
            &[i32v(1), i32v(65534), i32v(1), i32v(16)],
            &mut be,
        );
        assert!(r.is_ok());
        assert_eq!(res, vec![i32v(errno::FAULT as i32)]);
        assert!(be.written.is_empty());
    }

    #[test]
    fn fd_read_reports_actual_bytes_read() {
        let inst = mem_instance();
        let mut be = Mock {
            written: Vec::new(),
            read_data: b"abc".to_vec(),
        };
        setup_iovec(&inst, 0, 64, 8); // ask for 8, only 3 available
        let (res, r) = run(
            WASIOp::FdRead,
            &inst,
            &[i32v(0), i32v(0), i32v(1), i32v(16)],
            &mut be,
        );
        assert!(r.is_ok());
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(rd_u32(&inst, 16), Some(3));
        assert_eq!(mem_slice(&inst, 64, 3).unwrap(), b"abc");
    }

    #[test]
    fn fd_read_bad_fd() {
        let inst = mem_instance();
        let mut be = Mock {
            written: Vec::new(),
            read_data: Vec::new(),
        };
        setup_iovec(&inst, 0, 64, 8);
        let (res, r) = run(
            WASIOp::FdRead,
            &inst,
            &[i32v(9), i32v(0), i32v(1), i32v(16)],
            &mut be,
        );
        assert!(r.is_ok());
        assert_eq!(res, vec![i32v(errno::BADF as i32)]);
    }

    #[test]
    fn simple_ops() {
        let inst = mem_instance();
        let mut be = Mock {
            written: Vec::new(),
            read_data: Vec::new(),
        };
        let (res, _) = run(WASIOp::FdClose, &inst, &[i32v(99)], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        let (res, _) = run(
            WASIOp::FdSeek,
            &inst,
            &[i32v(1), Val::I64(0), i32v(0), i32v(24)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::NOSYS as i32)]);
        assert_eq!(rd_u32(&inst, 24), Some(0));
        // clock_time_get precision param is i64 (preview1 signature); clock
        // writes the backend's nanos
        let (res, _) = run(
            WASIOp::ClockTimeGet,
            &inst,
            &[i32v(0), Val::I64(0), i32v(32)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        let lo = rd_u32(&inst, 32).unwrap() as u64;
        let hi = rd_u32(&inst, 36).unwrap() as u64;
        assert_eq!(hi << 32 | lo, 123);
        // random_get fills the buffer; OOB pointer is EFAULT
        let (res, _) = run(WASIOp::RandomGet, &inst, &[i32v(40), i32v(8)], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(mem_slice(&inst, 40, 8).unwrap(), vec![0xAB; 8]);
        let (res, _) = run(WASIOp::RandomGet, &inst, &[i32v(65530), i32v(8)], &mut be);
        assert_eq!(res, vec![i32v(errno::FAULT as i32)]);
        // unknown function in a known module
        let (res, _) = run(WASIOp::Enosys, &inst, &[], &mut be);
        assert_eq!(res, vec![i32v(errno::NOSYS as i32)]);
    }

    #[test]
    fn args_and_environ_tables() {
        let inst = mem_instance();
        let mut be = Mock {
            written: Vec::new(),
            read_data: Vec::new(),
        };
        // args_sizes_get: 2 args, 4+1 + 3+1 = 9 bytes
        let (res, _) = run(WASIOp::ArgsSizesGet, &inst, &[i32v(48), i32v(52)], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(rd_u32(&inst, 48), Some(2));
        assert_eq!(rd_u32(&inst, 52), Some(9));
        // args_get: pointers at 56, strings at 64
        let (res, _) = run(WASIOp::ArgsGet, &inst, &[i32v(56), i32v(64)], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(rd_u32(&inst, 56), Some(64));
        assert_eq!(rd_u32(&inst, 60), Some(69));
        assert_eq!(mem_slice(&inst, 64, 9).unwrap(), b"prog\0--x\0");
        // environ_sizes_get: 1 var, 4 bytes
        let (res, _) = run(
            WASIOp::EnvironSizesGet,
            &inst,
            &[i32v(48), i32v(52)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(rd_u32(&inst, 48), Some(1));
        assert_eq!(rd_u32(&inst, 52), Some(4));
    }

    #[test]
    fn proc_exit_unwinds() {
        let inst = mem_instance();
        let mut be = Mock {
            written: Vec::new(),
            read_data: Vec::new(),
        };
        let (_, r) = run(WASIOp::ProcExit, &inst, &[i32v(7)], &mut be);
        assert!(matches!(r, Err(Error::Exit(7))));
    }
}
