//! Kernel glue (feature `kernel`): the embedder-provided allocator + panic
//! handler and the versioned ops-table block-device bridge — the kernel side
//! (kernel/fs/rust-fs.cc) fills in the tables and calls the C API below,
//! exactly like the wasm engine (wasm/kernel.rs + kernel/wasm.cc).

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::ffi::{c_char, c_void, CStr};
use core::ptr;
#[cfg(all(feature = "kernel", not(test)))]
use core::sync::atomic::{AtomicPtr, Ordering};

use crate::block::BlockDevice;
use crate::fs::FileSystem;
use crate::Error;

/// Engine version string (NUL-terminated).
#[no_mangle]
pub extern "C" fn moos_fs_version() -> *const c_char {
    concat!("moos-fs ", env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char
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

fn err_code(e: Error) -> i32 {
    match e {
        Error::Io => MOOS_FS_EIO,
        Error::BadBootSignature => MOOS_FS_EBADBOOT,
        Error::UnsupportedSectorSize => MOOS_FS_ESECTORSIZE,
        Error::NotFat32 => MOOS_FS_ENOTFS,
        Error::NotExt2 => MOOS_FS_ENOTFS,
        Error::NotFound => MOOS_FS_ENOENT,
        Error::NotADirectory => MOOS_FS_ENOTDIR,
        Error::IsADirectory => MOOS_FS_EISDIR,
        Error::NoSpace => MOOS_FS_ENOSPC,
        Error::Unsupported => MOOS_FS_EUNSUPPORTED,
        Error::Corrupt => MOOS_FS_ECORRUPT,
    }
}

/// A mounted file system (auto-detected kind) over the ops-table block device.
pub struct MoosFSMount {
    fs: Box<dyn FileSystem>,
    last_error: RefCell<Vec<u8>>,
}

#[cfg(all(feature = "kernel", not(test)))]
pub static OPS_PTR: AtomicPtr<MoosFSMountOps> = AtomicPtr::new(ptr::null_mut());

fn set_last_error(m: &MoosFSMount, err: *mut c_char, cap: usize, msg: &str) {
    let bytes = msg.as_bytes();
    let n = bytes.len().min(cap.saturating_sub(1));
    if !err.is_null() && cap > 0 {
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), err as *mut u8, n);
            *err.add(n) = 0;
        }
    }
    let mut v = bytes.to_vec();
    v.truncate(255);
    v.push(0);
    *m.last_error.borrow_mut() = v;
}

fn cstr<'a>(p: *const c_char) -> Result<&'a str, i32> {
    if p.is_null() {
        return Err(MOOS_FS_EINVAL);
    }
    unsafe { CStr::from_ptr(p) }.to_str().map_err(|_| MOOS_FS_EINVAL)
}

fn copy_name_out(name: &str, buf: *mut c_char, cap: usize) -> i32 {
    if buf.is_null() || cap == 0 {
        return MOOS_FS_EINVAL;
    }
    let bytes = name.as_bytes();
    let n = bytes.len().min(cap - 1);
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, n);
        *buf.add(n) = 0;
    }
    MOOS_FS_OK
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
    err: *mut c_char,
    err_cap: usize,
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
        })),
        Err(e) => {
            let msg = alloc::format!("{}", e);
            if !err.is_null() && err_cap > 0 {
                let bytes = msg.as_bytes();
                let n = bytes.len().min(err_cap - 1);
                ptr::copy_nonoverlapping(bytes.as_ptr(), err as *mut u8, n);
                *err.add(n) = 0;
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

/// NUL-terminated last error of `m` (empty string if none).
/// # Safety
/// `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_mount_last_error(m: *const MoosFSMount) -> *const c_char {
    static EMPTY: &[u8] = b"\0";
    let Some(m) = m.as_ref() else {
        return EMPTY.as_ptr() as *const c_char;
    };
    let v = m.last_error.borrow();
    if v.is_empty() {
        return EMPTY.as_ptr() as *const c_char;
    }
    v.as_ptr() as *const c_char
}

/// Look up `path`; on success the entry name is written to `name` and its
/// metadata to `out`. Returns a MOOS_FS_* code.
/// # Safety
/// raw pointers must be valid for the call; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_fs_lookup(
    m: *mut MoosFSMount,
    path: *const c_char,
    name: *mut c_char,
    name_cap: usize,
    out: *mut MoosFSEntryInfo,
) -> i32 {
    let m = &mut *m;
    let path = match cstr(path) {
        Ok(p) => p,
        Err(c) => return c,
    };
    if out.is_null() {
        return MOOS_FS_EINVAL;
    }
    match m.fs.lookup(path) {
        Ok(e) => {
            let rc = copy_name_out(&e.name, name, name_cap);
            if rc != MOOS_FS_OK {
                return rc;
            }
            *out = entry_info(&e);
            MOOS_FS_OK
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
    path: *const c_char,
    index: u64,
    name: *mut c_char,
    name_cap: usize,
    out: *mut MoosFSEntryInfo,
) -> i32 {
    let m = &mut *m;
    let path = match cstr(path) {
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
            if rc != MOOS_FS_OK {
                return rc;
            }
            *out = entry_info(e);
            1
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
    path: *const c_char,
    off: u64,
    buf: *mut u8,
    len: usize,
) -> i64 {
    let m = &mut *m;
    let path = match cstr(path) {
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
    path: *const c_char,
    off: u64,
    buf: *const u8,
    len: usize,
) -> i64 {
    let m = &mut *m;
    let path = match cstr(path) {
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
pub unsafe extern "C" fn moos_fs_create(m: *mut MoosFSMount, path: *const c_char, attr: u8) -> i32 {
    let m = &mut *m;
    let path = match cstr(path) {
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
pub unsafe extern "C" fn moos_fs_mkdir(m: *mut MoosFSMount, path: *const c_char) -> i32 {
    let m = &mut *m;
    let path = match cstr(path) {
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
pub unsafe extern "C" fn moos_fs_unlink(m: *mut MoosFSMount, path: *const c_char) -> i32 {
    let m = &mut *m;
    let path = match cstr(path) {
        Ok(p) => p,
        Err(c) => return c,
    };
    match m.fs.unlink(path) {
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
    use core::ffi::{c_char, c_void};
    use core::fmt::Write;
    use core::panic::PanicInfo;
    use core::sync::atomic::Ordering;

    use super::OPS_PTR;

    extern "C" {
        fn moos_fs_kmalloc(size: usize, align: usize) -> *mut c_void;
        fn moos_fs_kfree(ptr: *mut c_void);
        fn moos_fs_kpanic(msg: *const c_char) -> !;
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
        unsafe { moos_fs_kpanic(w.buf.as_ptr() as *const c_char) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::MemDisk;
    use alloc::string::String;
    use crate::fat32::mkfs;
    use alloc::rc::Rc;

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

    #[test]
    fn c_api_mount_write_read_unlink() {
        let ops = disk_ops();
        unsafe {
            let mut err = [0i8; 256];
            let m = moos_fs_mount(&ops as *const _, err.as_mut_ptr(), err.len());
            assert!(!m.is_null(), "mount failed: {}", CStr::from_ptr(err.as_ptr()).to_str().unwrap());

            let path = c"/HELLO.TXT".as_ptr();
            assert_eq!(moos_fs_create(m, path, 0x20), MOOS_FS_OK);
            let data = b"hello kernel fs";
            let n = moos_fs_write(m, path, 0, data.as_ptr(), data.len());
            assert_eq!(n, data.len() as i64);
            assert_eq!(moos_fs_flush(m), MOOS_FS_OK);

            let mut name = [0i8; 64];
            let mut info = MoosFSEntryInfo { attr: 0, first_cluster: 0, size: 0 };
            assert_eq!(
                moos_fs_lookup(m, path, name.as_mut_ptr(), name.len(), &mut info),
                MOOS_FS_OK
            );
            assert_eq!(CStr::from_ptr(name.as_ptr()).to_str().unwrap(), "HELLO.TXT");
            assert_eq!(info.size, data.len() as u64);

            let mut buf = [0u8; 64];
            let n = moos_fs_read(m, path, 0, buf.as_mut_ptr(), buf.len());
            assert_eq!(n, data.len() as i64);
            assert_eq!(&buf[..n as usize], data);

            // readdir of root lists HELLO.TXT
            let root = c"/".as_ptr();
            let mut name2 = [0i8; 64];
            let mut info2 = MoosFSEntryInfo { attr: 0, first_cluster: 0, size: 0 };
            let rc = moos_fs_read_dir(m, root, 0, name2.as_mut_ptr(), name2.len(), &mut info2);
            assert_eq!(rc, 1);
            assert_eq!(CStr::from_ptr(name2.as_ptr()).to_str().unwrap(), "HELLO.TXT");
            assert_eq!(moos_fs_read_dir(m, root, 1, name2.as_mut_ptr(), name2.len(), &mut info2), 0);

            assert_eq!(moos_fs_unlink(m, path), MOOS_FS_OK);
            assert_eq!(
                moos_fs_lookup(m, path, name.as_mut_ptr(), name.len(), &mut info),
                MOOS_FS_ENOENT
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
            let mut err = [0i8; 256];
            let m = moos_fs_mount(&ops as *const _, err.as_mut_ptr(), err.len());
            assert!(m.is_null());
            assert!(CStr::from_ptr(err.as_ptr()).to_str().unwrap().contains("not a FAT32"));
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
            let m = moos_fs_mount(&ops as *const _, core::ptr::null_mut(), 0);
            assert!(!m.is_null());
            let path = c"/HELLO.TXT".as_ptr();
            assert_eq!(moos_fs_create(m, path, 0x20), MOOS_FS_OK);
            // len 0 with null buf is fine (no from_raw_parts on null)
            assert_eq!(moos_fs_read(m, path, 0, core::ptr::null_mut(), 0), 0);
            assert_eq!(moos_fs_write(m, path, 0, core::ptr::null(), 0), 0);
            // null mount handle -> empty last error, not a panic
            assert_eq!(
                CStr::from_ptr(moos_fs_mount_last_error(core::ptr::null())).to_str().unwrap(),
                ""
            );
            moos_fs_mount_destroy(m);
        }
    }

    // keep Rc import used even if tests change
    #[allow(dead_code)]
    fn _unused(_: Rc<()>) {}
    #[allow(dead_code)]
    fn _unused2(_: String) {}
}
