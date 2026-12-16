//! Kernel glue (feature `kernel`): the embedder-provided allocator + panic
//! handler and the versioned ops-table block-device bridge — the kernel side
//! (kernel/fs/rust-fs.cc) fills in the tables and calls the C API below,
//! exactly like the wasm engine (wasm/kernel.rs + kernel/wasm.cc).

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::ffi::c_void;
use core::ptr;
#[cfg(all(feature = "kernel", not(test)))]
use core::sync::atomic::{AtomicPtr, Ordering};

use crate::block::BlockDevice;
use crate::fs::{FileHandle, FileSystem};
use crate::Error;

/// Engine version string (NUL-terminated).
///
/// # Safety
/// `len`, when non-null, must point to a writable `usize`.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_version(len: *mut usize) -> *const u8 {
    static V: &[u8] = concat!("moos-fs ", env!("CARGO_PKG_VERSION")).as_bytes();
    if !len.is_null() {
        unsafe { *len = V.len() };
    }
    V.as_ptr()
}

/// Version of the [`MoosFSBlockOps`] / [`MoosFSMountOps`] table layouts.
pub const MOOS_FS_OPS_VERSION: u32 = 1;

/// Versioned block-device ops table filled in by the kernel (one entry per
/// registered `block_dev`; see kernel/drivers/block/block.hh).
#[repr(C)]
pub struct MoosFSBlockOps {
    pub version: u32,
    pub sector_size: extern "C" fn() -> u32,
    pub num_sectors: extern "C" fn() -> u64,
    /// `buf` holds `nsec * sector_size()` bytes at absolute sector `lba`.
    pub read_sectors: extern "C" fn(lba: u64, buf: *mut u8, nsec: u32) -> i32,
    pub write_sectors: extern "C" fn(lba: u64, buf: *const u8, nsec: u32) -> i32,
    pub flush: extern "C" fn() -> i32,
}

/// Full versioned ops table handed to [`moos_fs_mount`]: allocator + block dev.
#[repr(C)]
pub struct MoosFSMountOps {
    pub version: u32,
    pub alloc: extern "C" fn(size: usize, align: usize) -> *mut c_void,
    pub dealloc: extern "C" fn(ptr: *mut c_void, size: usize, align: usize),
    pub block: MoosFSBlockOps,
}

/// [`BlockDevice`] implementation forwarding to the kernel's ops table.
pub struct OpsBlockDevice {
    ops: *const MoosFSBlockOps,
}

impl OpsBlockDevice {
    /// # Safety
    /// `ops` must point to a live `MoosFSBlockOps` with
    /// `version == MOOS_FS_OPS_VERSION` that outlives all uses.
    pub unsafe fn new(ops: *const MoosFSBlockOps) -> Self {
        assert!(!ops.is_null());
        assert!(unsafe { (*ops).version } == MOOS_FS_OPS_VERSION);
        OpsBlockDevice { ops }
    }
}

impl BlockDevice for OpsBlockDevice {
    fn sector_size(&self) -> u32 {
        unsafe { ((*self.ops).sector_size)() }
    }
    fn num_sectors(&self) -> u64 {
        unsafe { ((*self.ops).num_sectors)() }
    }
    fn read_sectors(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.sector_size() as usize;
        let nsec = buf.len() / ss;
        if !buf.len().is_multiple_of(ss) || nsec == 0 || nsec > u32::MAX as usize {
            return Err(Error::Io);
        }
        let rc = unsafe { ((*self.ops).read_sectors)(lba, buf.as_mut_ptr(), nsec as u32) };
        if rc == 0 {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }
    fn write_sectors(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        let ss = self.sector_size() as usize;
        let nsec = buf.len() / ss;
        if !buf.len().is_multiple_of(ss) || nsec == 0 || nsec > u32::MAX as usize {
            return Err(Error::Io);
        }
        let rc = unsafe { ((*self.ops).write_sectors)(lba, buf.as_ptr(), nsec as u32) };
        if rc == 0 {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }
    fn flush(&mut self) -> Result<(), Error> {
        if unsafe { ((*self.ops).flush)() } == 0 {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }
}

/// C-visible directory entry metadata (the name goes through a separate
/// out-buffer, see the API below).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MoosFSEntryInfo {
    pub attr: u8,
    pub first_cluster: u32,
    pub size: u64,
}

/// Error codes returned by the C API (0 = ok).
pub const MOOS_FS_OK: i32 = 0;
pub const MOOS_FS_EIO: i32 = -1;
pub const MOOS_FS_EBADBOOT: i32 = -2;
pub const MOOS_FS_ESECTORSIZE: i32 = -3;
pub const MOOS_FS_ENOTFS: i32 = -4;
pub const MOOS_FS_ENOENT: i32 = -5;
pub const MOOS_FS_ENOTDIR: i32 = -6;
pub const MOOS_FS_EISDIR: i32 = -7;
pub const MOOS_FS_ENOSPC: i32 = -8;
pub const MOOS_FS_EUNSUPPORTED: i32 = -9;
pub const MOOS_FS_EINVAL: i32 = -10;
pub const MOOS_FS_ECORRUPT: i32 = -11;
pub const MOOS_FS_EROFS: i32 = -12;
pub const MOOS_FS_ERANGE: i32 = -13;

fn err_code(e: Error) -> i32 {
    match e {
        Error::Io => MOOS_FS_EIO,
        Error::BadBootSignature => MOOS_FS_EBADBOOT,
        Error::UnsupportedSectorSize => MOOS_FS_ESECTORSIZE,
        Error::NotFat32 => MOOS_FS_ENOTFS,
        Error::NotFat16 => MOOS_FS_ENOTFS,
        Error::NotExt2 => MOOS_FS_ENOTFS,
        Error::NotIso9660 => MOOS_FS_ENOTFS,
        Error::NotFound => MOOS_FS_ENOENT,
        Error::NotADirectory => MOOS_FS_ENOTDIR,
        Error::IsADirectory => MOOS_FS_EISDIR,
        Error::NoSpace => MOOS_FS_ENOSPC,
        Error::ReadOnly => MOOS_FS_EROFS,
        Error::Unsupported => MOOS_FS_EUNSUPPORTED,
        Error::Corrupt => MOOS_FS_ECORRUPT,
    }
}

/// A mounted file system (auto-detected kind) over the ops-table block device.
pub struct MoosFSMount {
    fs: Box<dyn FileSystem>,
    last_error: RefCell<Vec<u8>>,
    /// open handles (id -> handle, None = free slot); a handle is the
    /// real identity of an open file, so unlink-while-open can defer the
    /// free until the last close
    handles: RefCell<Vec<Option<FileHandle>>>,
}

impl MoosFSMount {
    fn handle_alloc(&self, h: FileHandle) -> u32 {
        let mut v = self.handles.borrow_mut();
        for (i, slot) in v.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(h);
                return i as u32;
            }
        }
        v.push(Some(h));
        (v.len() - 1) as u32
    }

    fn handle_take(&self, id: u32) -> Option<FileHandle> {
        self.handles
            .borrow_mut()
            .get_mut(id as usize)
            .and_then(|s| s.take())
    }

    fn handle_get(&self, id: u32) -> Option<usize> {
        let v = self.handles.borrow();
        match v.get(id as usize) {
            Some(Some(_)) => Some(id as usize),
            _ => None,
        }
    }

    /// paths of currently open handles (for unlink-while-open deferral)
    fn open_path_count(&self, path: &str) -> usize {
        self.handles
            .borrow()
            .iter()
            .filter(|s| s.as_ref().is_some_and(|h| h.path == path))
            .count()
    }

    fn mark_handle_deleted(&self, path: &str) {
        for h in self.handles.borrow_mut().iter_mut().flatten() {
            if h.path == path {
                h.deleted = true;
            }
        }
    }
}

#[cfg(all(feature = "kernel", not(test)))]
pub static OPS_PTR: AtomicPtr<MoosFSMountOps> = AtomicPtr::new(ptr::null_mut());

/// Copy `msg` into the caller's buffer (clamped to `cap`) and remember it
/// as the mount's last error. No NUL is written: the length is the
/// contract, and `last_error` stores the bytes without a terminator.
fn set_last_error(m: &MoosFSMount, err: *mut u8, cap: usize, msg: &str) -> usize {
    let bytes = msg.as_bytes();
    let n = bytes.len().min(cap);
    if !err.is_null() && cap > 0 {
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), err, n) };
    }
    let mut v = bytes.to_vec();
    v.truncate(255);
    *m.last_error.borrow_mut() = v;
    n
}

/// A path/name argument: (ptr, len), never NUL-terminated and never
/// scanned for a NUL. The caller owns the bytes for the duration of the
/// call; only UTF-8 validity is checked here.
fn str_in<'a>(p: *const u8, len: usize) -> Result<&'a str, i32> {
    if p.is_null() {
        return if len == 0 {
            Ok("")
        } else {
            Err(MOOS_FS_EINVAL)
        };
    }
    let bytes = unsafe { core::slice::from_raw_parts(p, len) };
    core::str::from_utf8(bytes).map_err(|_| MOOS_FS_EINVAL)
}

/// Copy a name into the caller's buffer and return its length. No NUL is
/// written: the length is the contract. A name that does not fit is
/// [`MOOS_FS_ERANGE`], never a silently truncated name.
fn copy_name_out(name: &str, buf: *mut u8, cap: usize) -> i32 {
    if buf.is_null() {
        return MOOS_FS_EINVAL;
    }
    let bytes = name.as_bytes();
    if bytes.len() > cap {
        return MOOS_FS_ERANGE;
    }
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len()) };
    bytes.len() as i32
}

fn entry_info(e: &crate::fs::DirEntry) -> MoosFSEntryInfo {
    MoosFSEntryInfo {
        attr: e.attr,
        first_cluster: e.first_cluster,
        size: e.size,
    }
}

/// Mount the file system on the block device described by `ops`
/// (auto-detected: fat32 today, ext2 later). Returns null on error
/// (message in `err` / [`moos_fs_mount_last_error`]).
/// # Safety
/// `ops` must be a live `MoosFSMountOps` with matching version; the mount
/// and all objects from it must be destroyed before `ops` goes away.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_mount(
    ops: *const MoosFSMountOps,
    err: *mut u8,
    err_cap: usize,
    err_len: *mut usize,
) -> *mut MoosFSMount {
    assert!(!ops.is_null());
    assert!((*ops).version == MOOS_FS_OPS_VERSION);
    #[cfg(all(feature = "kernel", not(test)))]
    OPS_PTR.store(ops as *mut MoosFSMountOps, Ordering::Relaxed);
    let dev = OpsBlockDevice::new(&(*ops).block as *const MoosFSBlockOps);
    match crate::fs::mount(dev) {
        Ok(fs) => Box::into_raw(Box::new(MoosFSMount {
            fs,
            last_error: RefCell::new(Vec::new()),
            handles: RefCell::new(Vec::new()),
        })),
        Err(e) => {
            let msg = alloc::format!("{}", e);
            let n = if !err.is_null() && err_cap > 0 {
                let bytes = msg.as_bytes();
                let n = bytes.len().min(err_cap);
                ptr::copy_nonoverlapping(bytes.as_ptr(), err, n);
                n
            } else {
                0
            };
            if !err_len.is_null() {
                *err_len = n;
            }
            ptr::null_mut()
        }
    }
}

/// # Safety
/// `m` from `moos_fs_mount`, used once.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_mount_destroy(m: *mut MoosFSMount) {
    if !m.is_null() {
        drop(Box::from_raw(m));
    }
}

/// Last error of `m` as (ptr, len); empty if none. The bytes are NOT
/// NUL-terminated and stay valid until the next call on `m`.
/// # Safety
/// `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_mount_last_error(
    m: *const MoosFSMount,
    len: *mut usize,
) -> *const u8 {
    static EMPTY: &[u8] = b"";
    let Some(m) = m.as_ref() else {
        if !len.is_null() {
            *len = 0;
        }
        return EMPTY.as_ptr();
    };
    let v = m.last_error.borrow();
    if !len.is_null() {
        *len = v.len();
    }
    if v.is_empty() {
        return EMPTY.as_ptr();
    }
    v.as_ptr()
}

/// Look up `path`; on success the entry name is written to `name` and its
/// metadata to `out`. Returns a MOOS_FS_* code.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_lookup(
    m: *mut MoosFSMount,
    path: *const u8,
    path_len: usize,
    name: *mut u8,
    name_cap: usize,
    out: *mut MoosFSEntryInfo,
) -> i32 {
    let m = &mut *m;
    let path = match str_in(path, path_len) {
        Ok(p) => p,
        Err(c) => return c,
    };
    if out.is_null() {
        return MOOS_FS_EINVAL;
    }
    match m.fs.lookup(path) {
        Ok(e) => {
            let rc = copy_name_out(&e.name, name, name_cap);
            if rc < 0 {
                return rc;
            }
            *out = entry_info(&e);
            rc
        }
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// Iterate a directory: `index` 0.., returns 1 and fills `name`/`out` for
/// each entry, 0 at the end, negative MOOS_FS_* code on error.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_read_dir(
    m: *mut MoosFSMount,
    path: *const u8,
    path_len: usize,
    index: u64,
    name: *mut u8,
    name_cap: usize,
    out: *mut MoosFSEntryInfo,
) -> i32 {
    let m = &mut *m;
    let path = match str_in(path, path_len) {
        Ok(p) => p,
        Err(c) => return c,
    };
    if out.is_null() {
        return MOOS_FS_EINVAL;
    }
    match m.fs.read_dir(path) {
        Ok(entries) => {
            if index as usize >= entries.len() {
                return 0;
            }
            let e = &entries[index as usize];
            let rc = copy_name_out(&e.name, name, name_cap);
            if rc < 0 {
                return rc;
            }
            *out = entry_info(e);
            rc
        }
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// Read up to `len` bytes of `path` at absolute `off`; returns bytes read
/// (>= 0) or a negative MOOS_FS_* code.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_read(
    m: *mut MoosFSMount,
    path: *const u8,
    path_len: usize,
    off: u64,
    buf: *mut u8,
    len: usize,
) -> i64 {
    let m = &mut *m;
    let path = match str_in(path, path_len) {
        Ok(p) => p,
        Err(c) => return c as i64,
    };
    if buf.is_null() && len > 0 {
        return MOOS_FS_EINVAL as i64;
    }
    let buf: &mut [u8] = if len == 0 {
        &mut []
    } else {
        core::slice::from_raw_parts_mut(buf, len)
    };
    match m.fs.read_file(path, off, buf) {
        Ok(n) => n as i64,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e) as i64
        }
    }
}

/// Write `len` bytes of `buf` to `path` at absolute `off`; returns bytes
/// written (>= 0) or a negative MOOS_FS_* code.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_write(
    m: *mut MoosFSMount,
    path: *const u8,
    path_len: usize,
    off: u64,
    buf: *const u8,
    len: usize,
) -> i64 {
    let m = &mut *m;
    let path = match str_in(path, path_len) {
        Ok(p) => p,
        Err(c) => return c as i64,
    };
    if buf.is_null() && len > 0 {
        return MOOS_FS_EINVAL as i64;
    }
    let buf: &[u8] = if len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(buf, len)
    };
    match m.fs.write_at(path, off, buf) {
        Ok(n) => n as i64,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e) as i64
        }
    }
}

/// Create (or return the existing) entry `path` with fat `attr`.
/// # Safety
/// `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_create(
    m: *mut MoosFSMount,
    path: *const u8,
    path_len: usize,
    attr: u8,
) -> i32 {
    let m = &mut *m;
    let path = match str_in(path, path_len) {
        Ok(p) => p,
        Err(c) => return c,
    };
    match m.fs.create(path, attr) {
        Ok(_) => MOOS_FS_OK,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// # Safety
/// `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_mkdir(
    m: *mut MoosFSMount,
    path: *const u8,
    path_len: usize,
) -> i32 {
    let m = &mut *m;
    let path = match str_in(path, path_len) {
        Ok(p) => p,
        Err(c) => return c,
    };
    match m.fs.mkdir(path) {
        Ok(()) => MOOS_FS_OK,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// # Safety
/// `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_unlink(
    m: *mut MoosFSMount,
    path: *const u8,
    path_len: usize,
) -> i32 {
    let m = &mut *m;
    let path = match str_in(path, path_len) {
        Ok(p) => p,
        Err(c) => return c,
    };
    // unlink-while-open: with open handles on the path, only the dir
    // entry goes away now (mark_deleted); the resources are freed by
    // moos_fs_close on the last handle (deferred delete)
    let rc = if m.open_path_count(path) > 0 {
        m.mark_handle_deleted(path);
        m.fs.mark_deleted(path)
    } else {
        m.fs.unlink(path)
    };
    match rc {
        Ok(()) => MOOS_FS_OK,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// Open `path` (creating it with `attr` when `create` != 0) and return a
/// handle id (>= 0) — the open file's real identity, usable with
/// [`moos_fs_read_handle`]/[`moos_fs_write_handle`]/[`moos_fs_stat_handle`]
/// even after the path is unlinked. Negative MOOS_FS_* code on error.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_open(
    m: *mut MoosFSMount,
    path: *const u8,
    path_len: usize,
    create: u8,
    attr: u8,
) -> i32 {
    let m = &mut *m;
    let path = match str_in(path, path_len) {
        Ok(p) => p,
        Err(c) => return c,
    };
    match m.fs.open(path, create != 0, attr) {
        Ok(h) => m.handle_alloc(h) as i32,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// Close a handle; when the file was unlinked while open, its resources
/// are freed now. Returns a MOOS_FS_* code.
/// # Safety
/// `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_close(m: *mut MoosFSMount, handle: u32) -> i32 {
    let m = &mut *m;
    let Some(h) = m.handle_take(handle) else {
        return MOOS_FS_EINVAL;
    };
    match m.fs.close_handle(h) {
        Ok(()) => MOOS_FS_OK,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// Read up to `len` bytes through `handle` at absolute `off`; returns
/// bytes read (>= 0) or a negative MOOS_FS_* code.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_read_handle(
    m: *mut MoosFSMount,
    handle: u32,
    off: u64,
    buf: *mut u8,
    len: usize,
) -> i64 {
    let m = &mut *m;
    if buf.is_null() && len > 0 {
        return MOOS_FS_EINVAL as i64;
    }
    let Some(idx) = m.handle_get(handle) else {
        return MOOS_FS_EINVAL as i64;
    };
    let buf: &mut [u8] = if len == 0 {
        &mut []
    } else {
        core::slice::from_raw_parts_mut(buf, len)
    };
    let handles = m.handles.borrow();
    let h = handles[idx].as_ref().unwrap();
    match m.fs.read_handle(h, off, buf) {
        Ok(n) => n as i64,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e) as i64
        }
    }
}

/// Write `len` bytes of `buf` through `handle` at absolute `off`; returns
/// bytes written (>= 0) or a negative MOOS_FS_* code.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_write_handle(
    m: *mut MoosFSMount,
    handle: u32,
    off: u64,
    buf: *const u8,
    len: usize,
) -> i64 {
    let m = &mut *m;
    if buf.is_null() && len > 0 {
        return MOOS_FS_EINVAL as i64;
    }
    let Some(idx) = m.handle_get(handle) else {
        return MOOS_FS_EINVAL as i64;
    };
    let buf: &[u8] = if len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(buf, len)
    };
    let mut handles = m.handles.borrow_mut();
    let h = handles[idx].as_mut().unwrap();
    match m.fs.write_handle(h, off, buf) {
        Ok(n) => n as i64,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e) as i64
        }
    }
}

/// Stat through `handle` (no path re-resolution); fills `out`.
/// Returns a MOOS_FS_* code.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_stat_handle(
    m: *mut MoosFSMount,
    handle: u32,
    out: *mut MoosFSEntryInfo,
) -> i32 {
    let m = &mut *m;
    if out.is_null() {
        return MOOS_FS_EINVAL;
    }
    let Some(idx) = m.handle_get(handle) else {
        return MOOS_FS_EINVAL;
    };
    let handles = m.handles.borrow();
    let h = handles[idx].as_ref().unwrap();
    match m.fs.stat_handle(h) {
        Ok(e) => {
            *out = entry_info(&e);
            MOOS_FS_OK
        }
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// Set the size of the file behind `handle` (shrink frees the tail, grow
/// zero-fills). Returns a MOOS_FS_* code.
/// # Safety
/// `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_truncate_handle(
    m: *mut MoosFSMount,
    handle: u32,
    size: u64,
) -> i32 {
    let m = &mut *m;
    let Some(idx) = m.handle_get(handle) else {
        return MOOS_FS_EINVAL;
    };
    let mut handles = m.handles.borrow_mut();
    let h = handles[idx].as_mut().unwrap();
    match m.fs.truncate_handle(h, size) {
        Ok(()) => MOOS_FS_OK,
        Err(e) => {
            set_last_error(m, ptr::null_mut(), 0, &alloc::format!("{}", e));
            err_code(e)
        }
    }
}

/// Flush (FSInfo + device).
/// # Safety
/// `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_flush(m: *mut MoosFSMount) -> i32 {
    let m = &mut *m;
    match m.fs.flush() {
        Ok(()) => MOOS_FS_OK,
        Err(e) => err_code(e),
    }
}

// The allocator + panic handler only exist in real kernel builds; under the
// host test harness (std) they would clash with std's own. When linking
// several Rust staticlibs (wasm + fs) the kernel Makefile weakens the fs
// crate's __rust_* symbols so the wasm staticlib's win.
#[cfg(all(feature = "kernel", not(test)))]
mod imp {
    use core::alloc::{GlobalAlloc, Layout};
    use core::ffi::c_void;
    use core::fmt::Write;
    use core::panic::PanicInfo;
    use core::sync::atomic::Ordering;

    use super::OPS_PTR;

    extern "C" {
        fn moos_fs_kmalloc(size: usize, align: usize) -> *mut c_void;
        fn moos_fs_kfree(ptr: *mut c_void);
        fn moos_fs_kpanic(msg: *const u8, len: usize) -> !;
    }

    struct KernelAlloc;

    unsafe impl GlobalAlloc for KernelAlloc {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let ops = OPS_PTR.load(Ordering::Relaxed);
            if !ops.is_null() {
                unsafe { ((*ops).alloc)(l.size(), l.align()) as *mut u8 }
            } else {
                unsafe { moos_fs_kmalloc(l.size(), l.align().max(16)) as *mut u8 }
            }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            let ops = OPS_PTR.load(Ordering::Relaxed);
            if !ops.is_null() {
                unsafe { ((*ops).dealloc)(p as *mut c_void, l.size(), l.align()) }
            } else {
                unsafe { moos_fs_kfree(p as *mut c_void) }
            }
        }
    }

    #[global_allocator]
    static KERNEL_ALLOC: KernelAlloc = KernelAlloc;

    struct PanicBuf<'a> {
        buf: &'a mut [u8],
        len: usize,
    }

    impl Write for PanicBuf<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let n = s.len().min(self.buf.len() - self.len - 1);
            self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
            self.len += n;
            Ok(())
        }
    }

    #[panic_handler]
    fn on_panic(info: &PanicInfo) -> ! {
        let mut buf = [0u8; 256];
        let mut w = PanicBuf {
            buf: &mut buf,
            len: 0,
        };
        match info.location() {
            Some(loc) => {
                let _ = write!(w, "moos-fs panic at {}:{}: ", loc.file(), loc.line());
            }
            None => {
                let _ = write!(w, "moos-fs panic: ");
            }
        }
        let _ = write!(w, "{}", info.message());
        let _ = writeln!(w);
        unsafe { moos_fs_kpanic(w.buf.as_ptr(), w.len) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::MemDisk;
    use crate::fat32::mkfs;
    use crate::fs::ATTR_ARCHIVE;

    extern "C" fn m_sector_size() -> u32 {
        512
    }
    extern "C" fn m_num_sectors() -> u64 {
        64 * 2048
    }
    extern "C" fn m_read(_lba: u64, _buf: *mut u8, _nsec: u32) -> i32 {
        0 // unused in these tests (see OpsBlockDevice over a live table below)
    }
    extern "C" fn m_write(_lba: u64, _buf: *const u8, _nsec: u32) -> i32 {
        0
    }
    extern "C" fn m_flush() -> i32 {
        0
    }

    extern "C" fn mock_alloc(size: usize, align: usize) -> *mut c_void {
        unsafe {
            alloc::alloc::alloc(alloc::alloc::Layout::from_size_align(size, align.max(16)).unwrap())
                as *mut c_void
        }
    }
    extern "C" fn mock_dealloc(p: *mut c_void, size: usize, align: usize) {
        unsafe {
            alloc::alloc::dealloc(
                p as *mut u8,
                alloc::alloc::Layout::from_size_align(size, align.max(16)).unwrap(),
            )
        }
    }

    fn mock_mount_ops() -> MoosFSMountOps {
        MoosFSMountOps {
            version: MOOS_FS_OPS_VERSION,
            alloc: mock_alloc,
            dealloc: mock_dealloc,
            block: MoosFSBlockOps {
                version: MOOS_FS_OPS_VERSION,
                sector_size: m_sector_size,
                num_sectors: m_num_sectors,
                read_sectors: m_read,
                write_sectors: m_write,
                flush: m_flush,
            },
        }
    }

    #[test]
    fn ops_block_device_rejects_bad_geometry() {
        let ops = mock_mount_ops();
        let mut dev = unsafe { OpsBlockDevice::new(&ops.block as *const _) };
        assert_eq!(dev.sector_size(), 512);
        // odd-length buffer is not a whole number of sectors
        let mut buf = [0u8; 100];
        assert_eq!(dev.read_sectors(0, &mut buf), Err(Error::Io));
    }

    #[test]
    fn err_codes_cover_all_variants() {
        assert_eq!(err_code(Error::NotFound), MOOS_FS_ENOENT);
        assert_eq!(err_code(Error::NoSpace), MOOS_FS_ENOSPC);
        assert_eq!(err_code(Error::IsADirectory), MOOS_FS_EISDIR);
    }

    #[test]
    fn name_out_is_erange_when_it_does_not_fit() {
        let mut buf = [0u8; 4];
        // a truncated name would be silently wrong: report the short buffer
        assert_eq!(
            copy_name_out("HELLO.TXT", buf.as_mut_ptr(), buf.len()),
            MOOS_FS_ERANGE
        );
        assert_eq!(&buf, b"\0\0\0\0");
        let mut big = [0u8; 8];
        assert_eq!(copy_name_out("AB.TXT", big.as_mut_ptr(), big.len()), 6);
        assert_eq!(&big, b"AB.TXT\0\0");
        // exactly `cap` bytes long fits
        assert_eq!(copy_name_out("ABCD", buf.as_mut_ptr(), buf.len()), 4);
        assert_eq!(&buf, b"ABCD");
    }

    // Full C-API roundtrip over a real MemDisk wired through a static ops
    // table (the extern "C" fns below forward into it). The disk is a
    // thread_local so every #[test] (each runs on its own thread) gets a
    // fresh mkfs image — a shared static made tests order-dependent
    // (c_api_zero_len_and_null_safety failed with ENOENT whenever it ran
    // before the test that creates /HELLO.TXT).
    use std::cell::RefCell;
    thread_local! {
        static DISK: RefCell<MemDisk> = RefCell::new({
            let mut d = MemDisk::new(64 * 2048, 512);
            mkfs(&mut d, 64 * 2048, b"NO NAME    ").unwrap();
            d
        });
    }

    extern "C" fn d_read(lba: u64, buf: *mut u8, nsec: u32) -> i32 {
        let buf = unsafe { core::slice::from_raw_parts_mut(buf, nsec as usize * 512) };
        DISK.with(|d| match d.borrow_mut().read_sectors(lba, buf) {
            Ok(()) => 0,
            Err(_) => -1,
        })
    }
    extern "C" fn d_write(lba: u64, buf: *const u8, nsec: u32) -> i32 {
        let buf = unsafe { core::slice::from_raw_parts(buf, nsec as usize * 512) };
        DISK.with(|d| match d.borrow_mut().write_sectors(lba, buf) {
            Ok(()) => 0,
            Err(_) => -1,
        })
    }
    extern "C" fn d_flush() -> i32 {
        0
    }

    fn disk_ops() -> MoosFSMountOps {
        DISK.with(|_| ()); // touch so the thread-local image exists
        MoosFSMountOps {
            version: MOOS_FS_OPS_VERSION,
            alloc: mock_alloc,
            dealloc: mock_dealloc,
            block: MoosFSBlockOps {
                version: MOOS_FS_OPS_VERSION,
                sector_size: m_sector_size,
                num_sectors: m_num_sectors,
                read_sectors: d_read,
                write_sectors: d_write,
                flush: d_flush,
            },
        }
    }

    /// Decode a (ptr, len) pair returned by the C API as UTF-8.
    unsafe fn s(p: *const u8, len: usize) -> &'static str {
        core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, len) }).unwrap()
    }

    #[test]
    fn c_api_mount_write_read_unlink() {
        let ops = disk_ops();
        unsafe {
            let mut err = [0u8; 256];
            let mut errlen = 0usize;
            let m = moos_fs_mount(&ops as *const _, err.as_mut_ptr(), err.len(), &mut errlen);
            assert!(!m.is_null(), "mount failed: {}", s(err.as_ptr(), errlen));

            let path = b"/HELLO.TXT";
            assert_eq!(
                moos_fs_create(m, path.as_ptr(), path.len(), ATTR_ARCHIVE),
                MOOS_FS_OK
            );
            let data = b"hello kernel fs";
            let n = moos_fs_write(m, path.as_ptr(), path.len(), 0, data.as_ptr(), data.len());
            assert_eq!(n, data.len() as i64);
            assert_eq!(moos_fs_flush(m), MOOS_FS_OK);

            let mut name = [0u8; 64];
            let mut info = MoosFSEntryInfo {
                attr: 0,
                first_cluster: 0,
                size: 0,
            };
            let nlen = moos_fs_lookup(
                m,
                path.as_ptr(),
                path.len(),
                name.as_mut_ptr(),
                name.len(),
                &mut info,
            );
            assert_eq!(nlen, "HELLO.TXT".len() as i32);
            assert_eq!(s(name.as_ptr(), nlen as usize), "HELLO.TXT");
            assert_eq!(info.size, data.len() as u64);

            let mut buf = [0u8; 64];
            let n = moos_fs_read(m, path.as_ptr(), path.len(), 0, buf.as_mut_ptr(), buf.len());
            assert_eq!(n, data.len() as i64);
            assert_eq!(&buf[..n as usize], data);

            // readdir of root lists HELLO.TXT
            let root = b"/";
            let mut name2 = [0u8; 64];
            let mut info2 = MoosFSEntryInfo {
                attr: 0,
                first_cluster: 0,
                size: 0,
            };
            let rc = moos_fs_read_dir(
                m,
                root.as_ptr(),
                root.len(),
                0,
                name2.as_mut_ptr(),
                name2.len(),
                &mut info2,
            );
            assert_eq!(rc, "HELLO.TXT".len() as i32);
            assert_eq!(s(name2.as_ptr(), rc as usize), "HELLO.TXT");
            assert_eq!(
                moos_fs_read_dir(
                    m,
                    root.as_ptr(),
                    root.len(),
                    1,
                    name2.as_mut_ptr(),
                    name2.len(),
                    &mut info2
                ),
                0
            );

            assert_eq!(moos_fs_unlink(m, path.as_ptr(), path.len()), MOOS_FS_OK);
            assert_eq!(
                moos_fs_lookup(
                    m,
                    path.as_ptr(),
                    path.len(),
                    name.as_mut_ptr(),
                    name.len(),
                    &mut info
                ),
                MOOS_FS_ENOENT
            );
            moos_fs_mount_destroy(m);
        }
    }

    #[test]
    fn c_api_handle_unlink_while_open() {
        let ops = disk_ops();
        unsafe {
            let m = moos_fs_mount(
                &ops as *const _,
                core::ptr::null_mut(),
                0,
                core::ptr::null_mut(),
            );
            assert!(!m.is_null());
            let path = b"/OPEN.TXT";
            // create + open through the handle API
            let h = moos_fs_open(m, path.as_ptr(), path.len(), 1, ATTR_ARCHIVE);
            assert!(h >= 0, "open failed");
            let data = b"still readable";
            let n = moos_fs_write_handle(m, h as u32, 0, data.as_ptr(), data.len());
            assert_eq!(n, data.len() as i64);
            assert_eq!(moos_fs_flush(m), MOOS_FS_OK);

            // unlink while open: path lookup fails, but the handle's
            // read/stat still work (deferred delete)
            assert_eq!(moos_fs_unlink(m, path.as_ptr(), path.len()), MOOS_FS_OK);
            let mut name = [0u8; 64];
            let mut info = MoosFSEntryInfo {
                attr: 0,
                first_cluster: 0,
                size: 0,
            };
            assert_eq!(
                moos_fs_lookup(
                    m,
                    path.as_ptr(),
                    path.len(),
                    name.as_mut_ptr(),
                    name.len(),
                    &mut info
                ),
                MOOS_FS_ENOENT
            );
            let mut buf = [0u8; 64];
            let n = moos_fs_read_handle(m, h as u32, 0, buf.as_mut_ptr(), buf.len());
            assert_eq!(n, data.len() as i64);
            assert_eq!(&buf[..n as usize], data);
            let mut info2 = MoosFSEntryInfo {
                attr: 0,
                first_cluster: 0,
                size: 0,
            };
            assert_eq!(moos_fs_stat_handle(m, h as u32, &mut info2), MOOS_FS_OK);
            assert_eq!(info2.size, data.len() as u64);
            // write through the unlinked handle also works
            let more = b"+more";
            let n = moos_fs_write_handle(m, h as u32, data.len() as u64, more.as_ptr(), more.len());
            assert_eq!(n, more.len() as i64);
            // last close frees the entry (deferred delete): a fresh
            // create of the same name must succeed and read back empty
            assert_eq!(moos_fs_close(m, h as u32), MOOS_FS_OK);
            let h2 = moos_fs_open(m, path.as_ptr(), path.len(), 1, ATTR_ARCHIVE);
            assert!(h2 >= 0);
            let mut info3 = MoosFSEntryInfo {
                attr: 0,
                first_cluster: 0,
                size: 0,
            };
            assert_eq!(moos_fs_stat_handle(m, h2 as u32, &mut info3), MOOS_FS_OK);
            assert_eq!(info3.size, 0);
            assert_eq!(moos_fs_close(m, h2 as u32), MOOS_FS_OK);
            // bad handle ids are EINVAL, not a panic
            assert_eq!(moos_fs_close(m, 9999), MOOS_FS_EINVAL);
            assert_eq!(
                moos_fs_read_handle(m, 9999, 0, buf.as_mut_ptr(), buf.len()),
                MOOS_FS_EINVAL as i64
            );
            moos_fs_mount_destroy(m);
        }
    }

    #[test]
    fn c_api_mount_rejects_garbage() {
        // ops whose "disk" reads zeros -> no boot signature
        extern "C" fn z_read(_lba: u64, buf: *mut u8, nsec: u32) -> i32 {
            unsafe { core::ptr::write_bytes(buf, 0, nsec as usize * 512) };
            0
        }
        let ops = MoosFSMountOps {
            version: MOOS_FS_OPS_VERSION,
            alloc: mock_alloc,
            dealloc: mock_dealloc,
            block: MoosFSBlockOps {
                version: MOOS_FS_OPS_VERSION,
                sector_size: m_sector_size,
                num_sectors: m_num_sectors,
                read_sectors: z_read,
                write_sectors: m_write,
                flush: m_flush,
            },
        };
        unsafe {
            let mut err = [0u8; 256];
            let mut errlen = 0usize;
            let m = moos_fs_mount(&ops as *const _, err.as_mut_ptr(), err.len(), &mut errlen);
            assert!(m.is_null());
            assert!(s(err.as_ptr(), errlen).contains("unsupported file system"));
        }
    }

    #[test]
    fn corrupt_maps_to_its_own_code() {
        assert_eq!(err_code(Error::Corrupt), MOOS_FS_ECORRUPT);
    }

    #[test]
    fn c_api_zero_len_and_null_safety() {
        let ops = disk_ops();
        unsafe {
            let m = moos_fs_mount(
                &ops as *const _,
                core::ptr::null_mut(),
                0,
                core::ptr::null_mut(),
            );
            assert!(!m.is_null());
            let path = b"/HELLO.TXT";
            assert_eq!(
                moos_fs_create(m, path.as_ptr(), path.len(), ATTR_ARCHIVE),
                MOOS_FS_OK
            );
            // len 0 with null buf is fine (no from_raw_parts on null)
            assert_eq!(
                moos_fs_read(m, path.as_ptr(), path.len(), 0, core::ptr::null_mut(), 0),
                0
            );
            assert_eq!(
                moos_fs_write(m, path.as_ptr(), path.len(), 0, core::ptr::null(), 0),
                0
            );
            // null mount handle -> empty last error, not a panic
            let mut len = 1234usize;
            let p = moos_fs_mount_last_error(core::ptr::null(), &mut len);
            assert_eq!(len, 0);
            assert_eq!(s(p, len), "");
            moos_fs_mount_destroy(m);
        }
    }
}
