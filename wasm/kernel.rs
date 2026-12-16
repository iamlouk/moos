//! Kernel glue (feature `kernel`): the embedder-provided allocator + panic
//! handler and the ops-table-driven WASI backend — the only pieces of the
//! engine that talk to the C side (the cbindgen `wasm.h` API lives here).

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::ffi::c_void;
use core::ptr;
#[cfg(all(feature = "kernel", not(test)))]
use core::sync::atomic::{AtomicPtr, Ordering};

use crate::binary::Module;
use crate::interp::{Instance, Store, Val};
use crate::wasi::WASIBackend;

/// Engine version string (not NUL-terminated; the length is written to `len`).
///
/// # Safety
/// `len`, when non-null, must point to a writable `usize`.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_version(len: *mut usize) -> *const u8 {
    static V: &[u8] = concat!("moos-wasm ", env!("CARGO_PKG_VERSION")).as_bytes();
    if !len.is_null() {
        unsafe { *len = V.len() };
    }
    V.as_ptr()
}

/// Version of the [`MoosWASMWASIOps`] table layout. 2 added `path_open`
/// (WASI preview2 `wasi:filesystem` surface); 3 added the rest of the
/// preview2 filesystem surface (readdir, filestat, mkdir, unlink, rename);
/// 4 added `poll_oneoff` (WASI preview2 `wasi:io/poll`); 5 added the
/// `wasi:sockets` TCP ops (sock_tcp_create/connect/listen/accept); 6 added
/// `fd_filestat_set_size`.
pub const WASI_OPS_VERSION: u32 = 6;
pub const MOOS_OPS_VERSION: u32 = 1;

/// wasip2 `filestat` as the C side fills it — exactly the 64-byte
/// guest-memory layout (dev/ino/nlink/size/atim/mtim/ctim u64, filetype u8
/// at offset 16), so the engine can copy it into guest memory verbatim.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MoosWASMFilestat {
    pub dev: u64,
    pub ino: u64,
    pub filetype: u8,
    pub _pad: [u8; 7],
    pub nlink: u64,
    pub size: u64,
    pub atim: u64,
    pub mtim: u64,
    pub ctim: u64,
}

impl From<MoosWASMFilestat> for crate::wasi::Filestat {
    fn from(f: MoosWASMFilestat) -> Self {
        crate::wasi::Filestat {
            dev: f.dev,
            ino: f.ino,
            filetype: f.filetype,
            nlink: f.nlink,
            size: f.size,
            atim: f.atim,
            mtim: f.mtim,
            ctim: f.ctim,
        }
    }
}

impl From<crate::wasi::Filestat> for MoosWASMFilestat {
    fn from(f: crate::wasi::Filestat) -> Self {
        MoosWASMFilestat {
            dev: f.dev,
            ino: f.ino,
            filetype: f.filetype,
            _pad: [0; 7],
            nlink: f.nlink,
            size: f.size,
            atim: f.atim,
            mtim: f.mtim,
            ctim: f.ctim,
        }
    }
}

/// Versioned WASI ops table filled in by the kernel and handed to the engine.
#[repr(C)]
pub struct MoosWASMWASIOps {
    pub version: u32,
    pub write: extern "C" fn(fd: u32, buf: *const u8, len: usize) -> u32,
    pub read: extern "C" fn(fd: u32, buf: *mut u8, len: usize) -> i64,
    pub close: extern "C" fn(fd: u32) -> u32,
    pub seek: extern "C" fn(fd: u32, offset: i64, whence: u8, new_offset: *mut u64) -> u32,
    pub now_nanos: extern "C" fn(clock_id: u32) -> u64,
    pub random: extern "C" fn(buf: *mut u8, len: usize),
    pub args_count: extern "C" fn() -> u32,
    pub arg_len: extern "C" fn(i: u32) -> usize,
    pub arg_copy: extern "C" fn(i: u32, buf: *mut u8, len: usize),
    pub environ_count: extern "C" fn() -> u32,
    pub environ_len: extern "C" fn(i: u32) -> usize,
    pub environ_copy: extern "C" fn(i: u32, buf: *mut u8, len: usize),
    /// preview2 path-open: open `path` (relative to the preopen `dir_fd`)
    /// with the wasip2 `oflags` and the `rights_base` bits; on success the
    /// new fd is stored to `out_fd`; returns a WASI errno either way.
    pub path_open: extern "C" fn(
        dir_fd: u32,
        path: *const u8,
        path_len: usize,
        oflags: u32,
        rights_base: u64,
        fdflags: u32,
        out_fd: *mut u32,
    ) -> u32,
    /// preview2 fd-readdir: one entry at `cookie` on directory `fd`, copied
    /// into `name` (cap `name_cap`); on success stores the next cookie, the
    /// filetype and the name length (`*out_len == 0` = end of directory).
    /// Returns a WASI errno either way.
    pub dir_read: extern "C" fn(
        fd: u32,
        cookie: u64,
        name: *mut u8,
        name_cap: usize,
        next: *mut u64,
        ftype: *mut u8,
        out_len: *mut usize,
    ) -> u32,
    /// preview2 fd-filestat-get / path-filestat-get (`flags` = wasip2
    /// lookupflags; no symlinks exist, so it is ignored).
    pub fd_filestat_get: extern "C" fn(fd: u32, out: *mut MoosWASMFilestat) -> u32,
    pub path_filestat_get: extern "C" fn(
        dir_fd: u32,
        flags: u32,
        path: *const u8,
        path_len: usize,
        out: *mut MoosWASMFilestat,
    ) -> u32,
    /// preview2 fd-filestat-set-size: set file `fd`'s size to `size`. A
    /// descriptor with no size (stdio, a socket, a pipe) answers ENOSYS.
    pub fd_filestat_set_size: extern "C" fn(fd: u32, size: u64) -> u32,
    /// preview2 path-create-directory / path-unlink-file /
    /// path-remove-directory / path-rename.
    pub path_create_directory: extern "C" fn(dir_fd: u32, path: *const u8, path_len: usize) -> u32,
    pub path_unlink_file: extern "C" fn(dir_fd: u32, path: *const u8, path_len: usize) -> u32,
    pub path_remove_directory: extern "C" fn(dir_fd: u32, path: *const u8, path_len: usize) -> u32,
    pub path_rename: extern "C" fn(
        old_dir_fd: u32,
        old_path: *const u8,
        old_path_len: usize,
        new_dir_fd: u32,
        new_path: *const u8,
        new_path_len: usize,
    ) -> u32,
    /// preview2 `wasi:io/poll` poll-oneoff: `subs` holds `n * SUB_SIZE`
    /// canonical subscription bytes (the `wasi::poll` layout), the ready
    /// events are written to `events` (cap `events_cap` bytes, at most one
    /// EVENT_SIZE per subscription) and their count to `*nevents`.
    /// Returns a WASI errno either way.
    pub poll_oneoff: extern "C" fn(
        subs: *const u8,
        subs_len: usize,
        events: *mut u8,
        events_cap: usize,
        nevents: *mut usize,
    ) -> u32,
    /// wasip2 `wasi:sockets` TCP ops (pragmatic fd-based surface; socket
    /// fds are also readable/writable/closable through fd-read/fd-write/
    /// fd-close). `family` is the wasip2 address-family (0 = unspecified,
    /// 1 = ipv4; only ipv4 exists in-kernel). All return a WASI errno.
    pub sock_tcp_create: extern "C" fn(family: u32, out_fd: *mut u32) -> u32,
    /// connect socket `fd` to `addr` (4 raw IPv4 octets or a dotted quad) port
    /// `port`; blocks until established or failed.
    pub sock_tcp_connect:
        extern "C" fn(fd: u32, addr: *const u8, addr_len: usize, port: u16) -> u32,
    /// listen on `port` (backlog ignored: one connection per listen socket).
    pub sock_tcp_listen: extern "C" fn(fd: u32, port: u16, backlog: u32) -> u32,
    /// accept on listening socket `fd` (blocks until a connection arrives);
    /// the new fd is stored to `out_fd`.
    pub sock_tcp_accept: extern "C" fn(fd: u32, out_fd: *mut u32) -> u32,
}

/// WASI backend that forwards every host call to the kernel's ops table.
pub struct KernelWASI {
    ops: *const MoosWASMWASIOps,
}

impl KernelWASI {
    /// # Safety
    /// `ops` must point to a live `MoosWASMWASIOps` with
    /// `version == WASI_OPS_VERSION` that outlives the engine.
    pub unsafe fn new(ops: *const MoosWASMWASIOps) -> Self {
        assert!(!ops.is_null());
        assert!(unsafe { (*ops).version } == WASI_OPS_VERSION);
        KernelWASI { ops }
    }

    fn strs(
        count: extern "C" fn() -> u32,
        len: extern "C" fn(u32) -> usize,
        copy: extern "C" fn(u32, *mut u8, usize),
    ) -> Vec<Vec<u8>> {
        let n = count();
        let mut out = Vec::new();
        for i in 0..n {
            let mut s = alloc::vec![0u8; len(i)];
            copy(i, s.as_mut_ptr(), s.len());
            out.push(s);
        }
        out
    }
}

impl WASIBackend for KernelWASI {
    fn write(&mut self, fd: u32, buf: &[u8]) -> u32 {
        unsafe { ((*self.ops).write)(fd, buf.as_ptr(), buf.len()) }
    }
    fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<u32, u32> {
        let n = unsafe { ((*self.ops).read)(fd, buf.as_mut_ptr(), buf.len()) };
        if n < 0 {
            Err((-n) as u32)
        } else {
            Ok(n as u32)
        }
    }
    fn close(&mut self, fd: u32) -> u32 {
        unsafe { ((*self.ops).close)(fd) }
    }
    fn seek(&mut self, fd: u32, offset: i64, whence: u8, new_offset: &mut u64) -> u32 {
        unsafe { ((*self.ops).seek)(fd, offset, whence, new_offset as *mut u64) }
    }
    fn now_nanos(&mut self, clock_id: u32) -> u64 {
        unsafe { ((*self.ops).now_nanos)(clock_id) }
    }
    fn random(&mut self, buf: &mut [u8]) {
        unsafe { ((*self.ops).random)(buf.as_mut_ptr(), buf.len()) }
    }
    fn args(&self) -> Vec<Vec<u8>> {
        Self::strs(
            unsafe { (*self.ops).args_count },
            unsafe { (*self.ops).arg_len },
            unsafe { (*self.ops).arg_copy },
        )
    }
    fn environ(&self) -> Vec<Vec<u8>> {
        Self::strs(
            unsafe { (*self.ops).environ_count },
            unsafe { (*self.ops).environ_len },
            unsafe { (*self.ops).environ_copy },
        )
    }
    fn path_open(
        &mut self,
        dir_fd: u32,
        path: &[u8],
        oflags: u32,
        rights_base: u64,
        fdflags: u32,
    ) -> Result<u32, u32> {
        let mut fd = u32::MAX;
        let e = unsafe {
            ((*self.ops).path_open)(
                dir_fd,
                path.as_ptr(),
                path.len(),
                oflags,
                rights_base,
                fdflags,
                &mut fd,
            )
        };
        if e == crate::wasi::errno::SUCCESS {
            Ok(fd)
        } else {
            Err(e)
        }
    }
    fn readdir(&mut self, fd: u32, cookie: u64) -> Result<Option<(u64, u8, Vec<u8>)>, u32> {
        /// max guest name length pulled per dir_read call
        const DIR_NAME_MAX: usize = 256;
        let mut next = 0u64;
        let mut ftype = 0u8;
        let mut len = 0usize;
        let mut name = alloc::vec![0u8; DIR_NAME_MAX];
        let e = unsafe {
            ((*self.ops).dir_read)(
                fd,
                cookie,
                name.as_mut_ptr(),
                name.len(),
                &mut next,
                &mut ftype,
                &mut len,
            )
        };
        if e != crate::wasi::errno::SUCCESS {
            return Err(e);
        }
        if len == 0 {
            return Ok(None);
        }
        name.truncate(len);
        Ok(Some((next, ftype, name)))
    }
    fn fd_filestat_get(&mut self, fd: u32) -> Result<crate::wasi::Filestat, u32> {
        let mut st = MoosWASMFilestat::default();
        let e = unsafe { ((*self.ops).fd_filestat_get)(fd, &mut st) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(st.into())
        } else {
            Err(e)
        }
    }
    fn fd_filestat_set_size(&mut self, fd: u32, size: u64) -> Result<(), u32> {
        let e = unsafe { ((*self.ops).fd_filestat_set_size)(fd, size) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(())
        } else {
            Err(e)
        }
    }
    fn path_filestat_get(
        &mut self,
        dir_fd: u32,
        flags: u32,
        path: &[u8],
    ) -> Result<crate::wasi::Filestat, u32> {
        let mut st = MoosWASMFilestat::default();
        let e = unsafe {
            ((*self.ops).path_filestat_get)(dir_fd, flags, path.as_ptr(), path.len(), &mut st)
        };
        if e == crate::wasi::errno::SUCCESS {
            Ok(st.into())
        } else {
            Err(e)
        }
    }
    fn path_create_directory(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let e = unsafe { ((*self.ops).path_create_directory)(dir_fd, path.as_ptr(), path.len()) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(())
        } else {
            Err(e)
        }
    }
    fn path_unlink_file(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let e = unsafe { ((*self.ops).path_unlink_file)(dir_fd, path.as_ptr(), path.len()) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(())
        } else {
            Err(e)
        }
    }
    fn path_remove_directory(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let e = unsafe { ((*self.ops).path_remove_directory)(dir_fd, path.as_ptr(), path.len()) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(())
        } else {
            Err(e)
        }
    }
    fn path_rename(
        &mut self,
        old_dir_fd: u32,
        old_path: &[u8],
        new_dir_fd: u32,
        new_path: &[u8],
    ) -> Result<(), u32> {
        let e = unsafe {
            ((*self.ops).path_rename)(
                old_dir_fd,
                old_path.as_ptr(),
                old_path.len(),
                new_dir_fd,
                new_path.as_ptr(),
                new_path.len(),
            )
        };
        if e == crate::wasi::errno::SUCCESS {
            Ok(())
        } else {
            Err(e)
        }
    }
    fn poll_oneoff(&mut self, subs: &[u8]) -> Result<Vec<u8>, u32> {
        let sub_size = crate::wasi::poll::SUB_SIZE;
        let ev_size = crate::wasi::poll::EVENT_SIZE;
        let mut events = alloc::vec![0u8; (subs.len() / sub_size) * ev_size];
        let mut n = 0usize;
        let e = unsafe {
            ((*self.ops).poll_oneoff)(
                subs.as_ptr(),
                subs.len(),
                events.as_mut_ptr(),
                events.len(),
                &mut n,
            )
        };
        if e != crate::wasi::errno::SUCCESS {
            return Err(e);
        }
        events.truncate(n * ev_size);
        Ok(events)
    }
    fn sock_tcp_create(&mut self, family: u32) -> Result<u32, u32> {
        let mut fd = u32::MAX;
        let e = unsafe { ((*self.ops).sock_tcp_create)(family, &mut fd) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(fd)
        } else {
            Err(e)
        }
    }
    fn sock_tcp_connect(&mut self, fd: u32, addr: &[u8], port: u16) -> Result<(), u32> {
        let e = unsafe { ((*self.ops).sock_tcp_connect)(fd, addr.as_ptr(), addr.len(), port) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(())
        } else {
            Err(e)
        }
    }
    fn sock_tcp_listen(&mut self, fd: u32, port: u16, backlog: u32) -> Result<(), u32> {
        let e = unsafe { ((*self.ops).sock_tcp_listen)(fd, port, backlog) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(())
        } else {
            Err(e)
        }
    }
    fn sock_tcp_accept(&mut self, fd: u32) -> Result<u32, u32> {
        let mut out = u32::MAX;
        let e = unsafe { ((*self.ops).sock_tcp_accept)(fd, &mut out) };
        if e == crate::wasi::errno::SUCCESS {
            Ok(out)
        } else {
            Err(e)
        }
    }
    #[cfg(feature = "kernel")]
    fn fb_dims(&self) -> u64 {
        match current_ops() {
            Some(o) => (o.moos.fb_dims)(),
            None => 0,
        }
    }
    #[cfg(feature = "kernel")]
    fn fb_size(&self) -> u32 {
        match current_ops() {
            Some(o) => (o.moos.fb_size)(),
            None => 0,
        }
    }
    #[cfg(feature = "kernel")]
    fn fb_flush(&mut self, src: &[u8]) -> u32 {
        match current_ops() {
            Some(o) => (o.moos.fb_flush)(src.as_ptr(), src.len() as u32),
            None => crate::wasi::errno::NOSYS,
        }
    }
}

pub const MOOS_WASM_OPS_VERSION: u32 = 2;

/// `moos.*` host ops: the framebuffer (0 = no gpu on this machine).
#[repr(C)]
pub struct MoosWASMMoosOps {
    pub version: u32,
    /// framebuffer size in bytes, 0 when no virtio-gpu
    pub fb_size: extern "C" fn() -> u32,
    /// `(width << 32) | height`, 0 when no virtio-gpu
    pub fb_dims: extern "C" fn() -> u64,
    /// push `len` bytes (a frame copied out of the wasm memory) to the
    /// display; returns a wasi-style errno
    pub fb_flush: extern "C" fn(src: *const u8, len: u32) -> u32,
}

/// Full versioned ops table handed to [`moos_wasm_ctx_create`]: allocator,
/// JIT code memory (W^X), and the WASI + moos tables.
#[repr(C)]
pub struct MoosWASMOps {
    pub version: u32,
    pub alloc: extern "C" fn(size: usize, align: usize) -> *mut c_void,
    pub dealloc: extern "C" fn(ptr: *mut c_void, size: usize, align: usize),
    pub code_alloc: extern "C" fn(size: usize) -> *mut u8,
    pub code_protect: extern "C" fn(base: *mut u8, size: usize),
    pub code_free: extern "C" fn(base: *mut u8, size: usize),
    pub wasi: MoosWASMWASIOps,
    pub moos: MoosWASMMoosOps,
}

/// C-visible value (tag = Val discriminant, payload = raw bits).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MoosWASMVal {
    pub tag: u32,
    pub payload: u64,
}

pub const VAL_TAG_I32: u32 = 0;
pub const VAL_TAG_I64: u32 = 1;
pub const VAL_TAG_F32: u32 = 2;
pub const VAL_TAG_F64: u32 = 3;
pub const VAL_TAG_FUNCREF: u32 = 4;
pub const VAL_TAG_EXTERNREF: u32 = 5;

impl From<Val> for MoosWASMVal {
    fn from(v: Val) -> Self {
        match v {
            Val::I32(x) => MoosWASMVal {
                tag: VAL_TAG_I32,
                payload: x as u32 as u64,
            },
            Val::I64(x) => MoosWASMVal {
                tag: VAL_TAG_I64,
                payload: x as u64,
            },
            Val::F32(b) => MoosWASMVal {
                tag: VAL_TAG_F32,
                payload: b as u64,
            },
            Val::F64(b) => MoosWASMVal {
                tag: VAL_TAG_F64,
                payload: b,
            },
            Val::FuncRef(f) => MoosWASMVal {
                tag: VAL_TAG_FUNCREF,
                payload: f.unwrap_or(u32::MAX) as u64,
            },
            Val::ExternRef(h) => MoosWASMVal {
                tag: VAL_TAG_EXTERNREF,
                payload: h,
            },
        }
    }
}

impl From<MoosWASMVal> for Val {
    fn from(v: MoosWASMVal) -> Self {
        match v.tag {
            VAL_TAG_I32 => Val::I32(v.payload as u32 as i32),
            VAL_TAG_I64 => Val::I64(v.payload as i64),
            VAL_TAG_F32 => Val::F32(v.payload as u32),
            VAL_TAG_F64 => Val::F64(v.payload),
            VAL_TAG_FUNCREF => Val::FuncRef(if v.payload == u32::MAX as u64 {
                None
            } else {
                Some(v.payload as u32)
            }),
            _ => Val::ExternRef(v.payload),
        }
    }
}

pub struct MoosWASMCtx {
    store: Store,
    last_error: RefCell<Vec<u8>>,
}

pub struct MoosWASMModule(pub Rc<Module>);
pub struct MoosWASMInstance(pub Rc<Instance>);

#[cfg(all(feature = "kernel", not(test)))]
pub static OPS_PTR: AtomicPtr<MoosWASMOps> = AtomicPtr::new(ptr::null_mut());

/// The ops table of the live ctx (for the nostd JIT code-mem path).
#[cfg(feature = "kernel")]
pub(crate) fn current_ops() -> Option<&'static MoosWASMOps> {
    #[cfg(not(test))]
    {
        let p = OPS_PTR.load(Ordering::Relaxed);
        if p.is_null() {
            None
        } else {
            Some(unsafe { &*p })
        }
    }
    #[cfg(test)]
    {
        None
    }
}

fn set_last_error(ctx: &MoosWASMCtx, msg: &str) {
    let mut v = msg.as_bytes().to_vec();
    v.truncate(255);
    *ctx.last_error.borrow_mut() = v;
}

/// Read a `(ptr, len)` C string argument as a str slice ("" when null).
///
/// # Safety
/// `name` must be valid for `name_len` bytes.
unsafe fn name_str<'a>(name: *const u8, name_len: usize) -> &'a str {
    if name.is_null() {
        return "";
    }
    core::str::from_utf8(core::slice::from_raw_parts(name, name_len)).unwrap_or("")
}

/// # Safety
/// `ops` must be a live `MoosWASMOps` with matching version; the ctx and all
/// objects from it must be destroyed before `ops` goes away.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_ctx_create(ops: *const MoosWASMOps) -> *mut MoosWASMCtx {
    assert!(!ops.is_null());
    assert!((*ops).version == MOOS_WASM_OPS_VERSION);
    #[cfg(all(feature = "kernel", not(test)))]
    OPS_PTR.store(ops as *mut MoosWASMOps, Ordering::Relaxed);
    let mut store = Store::new();
    store.set_wasi(Rc::new(RefCell::new(KernelWASI::new(
        &(*ops).wasi as *const _,
    ))));
    Box::into_raw(Box::new(MoosWASMCtx {
        store,
        last_error: RefCell::new(Vec::new()),
    }))
}

/// # Safety
/// `ctx` from `moos_wasm_ctx_create`, used once.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_ctx_destroy(ctx: *mut MoosWASMCtx) {
    if !ctx.is_null() {
        drop(Box::from_raw(ctx));
    }
}

/// 0 = interpreter, 1 = JIT.
/// # Safety
/// `ctx` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_ctx_set_backend(ctx: *mut MoosWASMCtx, backend: u32) {
    (*ctx).store.set_jit(backend == 1);
}

/// Last error of `ctx` as (ptr, len) — not NUL-terminated; the length (0 when
/// there is no error) is written to `len`.
/// # Safety
/// `ctx` must be live; `len`, when non-null, must point to a writable `usize`.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_ctx_last_error(
    ctx: *const MoosWASMCtx,
    len: *mut usize,
) -> *const u8 {
    static EMPTY: &[u8] = b"";
    let v = ctx.as_ref().unwrap().last_error.borrow();
    if !len.is_null() {
        unsafe { *len = v.len() };
    }
    if v.is_empty() {
        return EMPTY.as_ptr();
    }
    v.as_ptr()
}

/// Decode + validate a module. Returns null on error (message in the ctx's
/// last error, see [`moos_wasm_ctx_last_error`]).
/// # Safety
/// raw pointers must be valid for the call.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_module_load(
    ctx: *mut MoosWASMCtx,
    bytes: *const u8,
    len: usize,
) -> *mut MoosWASMModule {
    let ctx = &mut *ctx;
    let slice = core::slice::from_raw_parts(bytes, len);
    match crate::binary::decode(slice).and_then(|m| crate::validate::validate(&m).map(|_| m)) {
        Ok(m) => Box::into_raw(Box::new(MoosWASMModule(Rc::new(m)))),
        Err(e) => {
            set_last_error(ctx, &alloc::format!("{}", e));
            ptr::null_mut()
        }
    }
}

/// # Safety
/// `m` from `moos_wasm_module_load`, used once.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_module_free(m: *mut MoosWASMModule) {
    if !m.is_null() {
        drop(Box::from_raw(m));
    }
}

/// # Safety
/// raw pointers valid; `m` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_instantiate(
    ctx: *mut MoosWASMCtx,
    m: *const MoosWASMModule,
) -> *mut MoosWASMInstance {
    let ctx = &mut *ctx;
    match ctx.store.instantiate((*m).0.clone()) {
        Ok(inst) => Box::into_raw(Box::new(MoosWASMInstance(inst))),
        Err(e) => {
            set_last_error(ctx, &alloc::format!("{}", e));
            ptr::null_mut()
        }
    }
}

/// # Safety
/// `inst` from `moos_wasm_instantiate`, used once.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_instance_free(inst: *mut MoosWASMInstance) {
    if !inst.is_null() {
        drop(Box::from_raw(inst));
    }
}

/// Invoke export `name` (ptr + len, not NUL-terminated). Returns 0 on success
/// (results in `rets`), -1 on trap/error (message in the ctx's last error), or
/// the `proc_exit` code.
/// # Safety
/// raw pointers valid for the call.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_invoke(
    ctx: *mut MoosWASMCtx,
    inst: *const MoosWASMInstance,
    name: *const u8,
    name_len: usize,
    args: *const MoosWASMVal,
    nargs: usize,
    rets: *mut MoosWASMVal,
    rets_cap: usize,
) -> i32 {
    let ctx = &mut *ctx;
    let name = unsafe { name_str(name, name_len) };
    let arg_slice: &[MoosWASMVal] = if args.is_null() {
        &[]
    } else {
        core::slice::from_raw_parts(args, nargs)
    };
    let args: Vec<Val> = arg_slice.iter().map(|v| Val::from(*v)).collect();
    match ctx.store.invoke_export(&(*inst).0, name, &args) {
        Ok(results) => {
            for (i, r) in results.iter().enumerate() {
                if i < rets_cap && !rets.is_null() {
                    *rets.add(i) = MoosWASMVal::from(*r);
                }
            }
            0
        }
        Err(crate::Error::Exit(code)) => code as i32,
        Err(e) => {
            set_last_error(ctx, &alloc::format!("{}", e));
            -1
        }
    }
}

/// # Safety
/// raw pointers valid.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_global_get(
    ctx: *mut MoosWASMCtx,
    inst: *const MoosWASMInstance,
    name: *const u8,
    name_len: usize,
    out: *mut MoosWASMVal,
) -> i32 {
    let ctx = &mut *ctx;
    let name = unsafe { name_str(name, name_len) };
    match ctx.store.get_global_export(&(*inst).0, name) {
        Ok(v) if !out.is_null() => {
            *out = MoosWASMVal::from(v);
            0
        }
        Ok(_) => {
            set_last_error(ctx, "global_get: null out pointer");
            -1
        }
        Err(e) => {
            set_last_error(ctx, &alloc::format!("{}", e));
            -1
        }
    }
}

/// # Safety
/// raw pointers valid.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_global_set(
    ctx: *mut MoosWASMCtx,
    inst: *const MoosWASMInstance,
    name: *const u8,
    name_len: usize,
    v: MoosWASMVal,
) -> i32 {
    let ctx = &mut *ctx;
    let name = unsafe { name_str(name, name_len) };
    match ctx.store.set_global_export(&(*inst).0, name, Val::from(v)) {
        Ok(()) => 0,
        Err(e) => {
            set_last_error(ctx, &alloc::format!("{}", e));
            -1
        }
    }
}

// The allocator + panic handler only exist in real kernel builds; under the
// host test harness (std) they would clash with std's own.
#[cfg(all(feature = "kernel", not(test)))]
mod imp {
    use core::alloc::{GlobalAlloc, Layout};
    use core::ffi::c_void;
    use core::sync::atomic::Ordering;

    use super::OPS_PTR;
    use core::fmt::Write;
    use core::panic::PanicInfo;

    extern "C" {
        fn moos_wasm_kmalloc(size: usize, align: usize) -> *mut c_void;
        fn moos_wasm_kfree(ptr: *mut c_void);
        fn moos_wasm_kpanic(msg: *const u8, len: usize) -> !;
    }

    struct KernelAlloc;

    unsafe impl GlobalAlloc for KernelAlloc {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let ops = OPS_PTR.load(Ordering::Relaxed);
            if !ops.is_null() {
                unsafe { ((*ops).alloc)(l.size(), l.align()) as *mut u8 }
            } else {
                unsafe { moos_wasm_kmalloc(l.size(), l.align().max(16)) as *mut u8 }
            }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            let ops = OPS_PTR.load(Ordering::Relaxed);
            if !ops.is_null() {
                unsafe { ((*ops).dealloc)(p as *mut c_void, l.size(), l.align()) }
            } else {
                unsafe { moos_wasm_kfree(p as *mut c_void) }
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
            let n = s.len().min(self.buf.len() - self.len);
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
                let _ = write!(w, "moos-wasm panic at {}:{}: ", loc.file(), loc.line());
            }
            None => {
                let _ = write!(w, "moos-wasm panic: ");
            }
        }
        let _ = write!(w, "{}", info.message());
        let _ = write!(w, "\n");
        unsafe { moos_wasm_kpanic(w.buf.as_ptr(), w.len) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    fn last_error_str(ctx: *const MoosWASMCtx) -> String {
        let mut len = 0usize;
        let p = unsafe { moos_wasm_ctx_last_error(ctx, &mut len) };
        String::from(core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, len) }).unwrap())
    }

    extern "C" fn mock_write(fd: u32, buf: *const u8, len: usize) -> u32 {
        assert_eq!(fd, 1);
        assert_eq!(unsafe { core::slice::from_raw_parts(buf, len) }, b"hi");
        0
    }
    extern "C" fn mock_read(_fd: u32, buf: *mut u8, len: usize) -> i64 {
        let s = b"ab";
        unsafe { core::ptr::copy_nonoverlapping(s.as_ptr(), buf, s.len().min(len)) };
        s.len() as i64
    }
    extern "C" fn mock_read_err(_fd: u32, _buf: *mut u8, _len: usize) -> i64 {
        -8 // EBADF
    }
    extern "C" fn mock_close(_fd: u32) -> u32 {
        0
    }
    extern "C" fn mock_seek(_fd: u32, off: i64, _whence: u8, new: *mut u64) -> u32 {
        assert_eq!(off, 42);
        unsafe { *new = 42 };
        0
    }
    extern "C" fn mock_now(_clock: u32) -> u64 {
        123456789
    }
    extern "C" fn mock_random(buf: *mut u8, len: usize) {
        unsafe { core::ptr::write_bytes(buf, 0xAB, len) };
    }
    extern "C" fn mock_args_count() -> u32 {
        2
    }
    extern "C" fn mock_arg_len(i: u32) -> usize {
        [3, 4][i as usize]
    }
    extern "C" fn mock_arg_copy(i: u32, buf: *mut u8, len: usize) {
        let s: &[u8] = match i {
            0 => b"foo",
            _ => b"barz",
        };
        unsafe { core::ptr::copy_nonoverlapping(s.as_ptr(), buf, len) };
    }
    extern "C" fn mock_zero() -> u32 {
        0
    }
    extern "C" fn mock_nop_len(_i: u32) -> usize {
        0
    }
    extern "C" fn mock_nop_copy(_i: u32, _buf: *mut u8, _len: usize) {}
    extern "C" fn mock_path_open(
        dir_fd: u32,
        path: *const u8,
        path_len: usize,
        _oflags: u32,
        _rights: u64,
        _fdflags: u32,
        out_fd: *mut u32,
    ) -> u32 {
        assert_eq!(dir_fd, crate::wasi2::PREOPEN_FD);
        let p = unsafe { core::slice::from_raw_parts(path, path_len) };
        if p == b"nope" {
            return 44; // ENOENT
        }
        unsafe { *out_fd = 4 };
        0
    }
    extern "C" fn mock_dir_read(
        fd: u32,
        cookie: u64,
        name: *mut u8,
        name_cap: usize,
        next: *mut u64,
        ftype: *mut u8,
        out_len: *mut usize,
    ) -> u32 {
        if fd != 3 {
            return 8; // EBADF
        }
        if cookie > 0 {
            unsafe { *out_len = 0 }; // end
            return 0;
        }
        let n = b"entry".len().min(name_cap);
        unsafe {
            core::ptr::copy_nonoverlapping(b"entry".as_ptr(), name, n);
            *next = 1;
            *ftype = 7; // regular file
            *out_len = n;
        }
        0
    }
    extern "C" fn mock_fd_filestat_get(fd: u32, out: *mut MoosWASMFilestat) -> u32 {
        if fd != 3 {
            return 8; // EBADF
        }
        unsafe {
            (*out).filetype = 3; // directory
            (*out).size = 42;
        }
        0
    }
    extern "C" fn mock_fd_filestat_set_size(fd: u32, size: u64) -> u32 {
        if fd != 3 {
            return 8; // EBADF
        }
        if size == u64::MAX {
            return 31; // EISDIR: the mock fd 3 is a directory
        }
        0
    }
    extern "C" fn mock_path_filestat_get(
        dir_fd: u32,
        _flags: u32,
        path: *const u8,
        path_len: usize,
        out: *mut MoosWASMFilestat,
    ) -> u32 {
        assert_eq!(dir_fd, 3);
        let p = unsafe { core::slice::from_raw_parts(path, path_len) };
        if p == b"nope" {
            return 44;
        }
        unsafe {
            (*out).filetype = 7;
            (*out).size = 9;
        }
        0
    }
    extern "C" fn mock_path_leaf(dir_fd: u32, _path: *const u8, _path_len: usize) -> u32 {
        assert_eq!(dir_fd, 3);
        0
    }
    extern "C" fn mock_path_rename(
        old_dir: u32,
        _old: *const u8,
        _old_len: usize,
        new_dir: u32,
        _new: *const u8,
        _new_len: usize,
    ) -> u32 {
        if old_dir == 3 && new_dir == 3 {
            0
        } else {
            8 // EBADF
        }
    }
    extern "C" fn mock_sock_tcp_create(family: u32, out_fd: *mut u32) -> u32 {
        if family > 1 {
            return 28; // EINVAL: only unspecified/ipv4
        }
        unsafe { *out_fd = 64 };
        0
    }
    extern "C" fn mock_sock_tcp_connect(
        fd: u32,
        addr: *const u8,
        addr_len: usize,
        port: u16,
    ) -> u32 {
        if fd != 64 || port != 18084 {
            return 8; // EBADF
        }
        let a = unsafe { core::slice::from_raw_parts(addr, addr_len) };
        if a == [10, 0, 2, 2] {
            0
        } else {
            28 // EINVAL
        }
    }
    extern "C" fn mock_sock_tcp_listen(fd: u32, port: u16, _backlog: u32) -> u32 {
        if fd == 64 && port == 2223 {
            0
        } else {
            8 // EBADF
        }
    }
    extern "C" fn mock_sock_tcp_accept(fd: u32, out_fd: *mut u32) -> u32 {
        if fd != 64 {
            return 8; // EBADF
        }
        unsafe { *out_fd = 65 };
        0
    }
    extern "C" fn mock_poll_oneoff(
        subs: *const u8,
        subs_len: usize,
        events: *mut u8,
        events_cap: usize,
        nevents: *mut usize,
    ) -> u32 {
        use crate::wasi::poll;
        let subs = unsafe { core::slice::from_raw_parts(subs, subs_len) };
        if subs_len == 0
            || !subs_len.is_multiple_of(poll::SUB_SIZE)
            || subs_len / poll::SUB_SIZE > 64
        {
            return 28; // EINVAL
        }
        let n = subs_len / poll::SUB_SIZE;
        if events_cap < n * poll::EVENT_SIZE {
            return 28;
        }
        let mut written = 0usize;
        for i in 0..n {
            let s = &subs[i * poll::SUB_SIZE..(i + 1) * poll::SUB_SIZE];
            if s[poll::SUB_KIND] == poll::KIND_CLOCK {
                continue; // mock: clocks never fire
            }
            let e = &mut unsafe { core::slice::from_raw_parts_mut(events, events_cap) }
                [written * poll::EVENT_SIZE..(written + 1) * poll::EVENT_SIZE];
            e[poll::EVENT_USERDATA..poll::EVENT_USERDATA + 8]
                .copy_from_slice(&s[poll::SUB_USERDATA..poll::SUB_USERDATA + 8]);
            e[poll::EVENT_KIND] = s[poll::SUB_KIND];
            written += 1;
        }
        unsafe { *nevents = written };
        0
    }

    fn mock_ops() -> MoosWASMWASIOps {
        MoosWASMWASIOps {
            version: WASI_OPS_VERSION,
            write: mock_write,
            read: mock_read,
            close: mock_close,
            seek: mock_seek,
            now_nanos: mock_now,
            random: mock_random,
            args_count: mock_args_count,
            arg_len: mock_arg_len,
            arg_copy: mock_arg_copy,
            environ_count: mock_zero,
            environ_len: mock_nop_len,
            environ_copy: mock_nop_copy,
            path_open: mock_path_open,
            dir_read: mock_dir_read,
            fd_filestat_get: mock_fd_filestat_get,
            path_filestat_get: mock_path_filestat_get,
            fd_filestat_set_size: mock_fd_filestat_set_size,
            path_create_directory: mock_path_leaf,
            path_unlink_file: mock_path_leaf,
            path_remove_directory: mock_path_leaf,
            path_rename: mock_path_rename,
            poll_oneoff: mock_poll_oneoff,
            sock_tcp_create: mock_sock_tcp_create,
            sock_tcp_connect: mock_sock_tcp_connect,
            sock_tcp_listen: mock_sock_tcp_listen,
            sock_tcp_accept: mock_sock_tcp_accept,
        }
    }

    #[test]
    fn kernel_wasi_forwards_to_ops() {
        let ops = mock_ops();
        let mut be = unsafe { KernelWASI::new(&ops as *const _) };
        assert_eq!(be.write(1, b"hi"), 0);
        let mut buf = [0u8; 8];
        assert_eq!(be.read(0, &mut buf), Ok(2));
        assert_eq!(&buf[..2], b"ab");
        assert_eq!(be.close(1), 0);
        let mut new = 0u64;
        assert_eq!(be.seek(1, 42, 0, &mut new), 0);
        assert_eq!(new, 42);
        assert_eq!(be.now_nanos(0), 123456789);
        be.random(&mut buf);
        assert!(buf.iter().all(|b| *b == 0xAB));
        assert_eq!(be.args(), vec![b"foo".to_vec(), b"barz".to_vec()]);
        assert_eq!(be.environ(), Vec::<Vec<u8>>::new());
        assert_eq!(be.path_open(crate::wasi2::PREOPEN_FD, b"x", 0, 0, 0), Ok(4));
        assert_eq!(
            be.path_open(crate::wasi2::PREOPEN_FD, b"nope", 0, 0, 0),
            Err(44)
        );
        // the preview2 filesystem ops forward to the new table entries
        assert_eq!(be.readdir(3, 0), Ok(Some((1, 7, b"entry".to_vec()))));
        assert_eq!(be.readdir(3, 1), Ok(None));
        assert_eq!(be.readdir(9, 0), Err(8));
        let st = be.fd_filestat_get(3).unwrap();
        assert_eq!(st.filetype, 3);
        assert_eq!(st.size, 42);
        assert_eq!(be.fd_filestat_get(9), Err(8));
        let st = be.path_filestat_get(3, 0, b"x").unwrap();
        assert_eq!(st.filetype, 7);
        assert_eq!(st.size, 9);
        assert_eq!(be.path_filestat_get(3, 0, b"nope"), Err(44));
        assert_eq!(be.fd_filestat_set_size(3, 0), Ok(()));
        assert_eq!(be.fd_filestat_set_size(3, u64::MAX), Err(31)); // EISDIR
        assert_eq!(be.fd_filestat_set_size(9, 0), Err(8)); // EBADF
        assert_eq!(be.path_create_directory(3, b"d"), Ok(()));
        assert_eq!(be.path_unlink_file(3, b"f"), Ok(()));
        assert_eq!(be.path_remove_directory(3, b"d"), Ok(()));
        assert_eq!(be.path_rename(3, b"a", 3, b"b"), Ok(()));
        assert_eq!(be.path_rename(9, b"a", 3, b"b"), Err(8));
        // poll_oneoff forwards the subscription blob and unpacks the events
        use crate::wasi::poll;
        let mut subs = alloc::vec![0u8; 2 * poll::SUB_SIZE];
        subs[poll::SUB_KIND] = poll::KIND_FD_WRITE;
        subs[poll::SUB_FD..poll::SUB_FD + 4].copy_from_slice(&1u32.to_le_bytes());
        subs[poll::SUB_SIZE + poll::SUB_KIND] = poll::KIND_CLOCK;
        let events = be.poll_oneoff(&subs).unwrap();
        assert_eq!(events.len(), poll::EVENT_SIZE); // only the fd sub fired
        assert_eq!(events[poll::EVENT_KIND], poll::KIND_FD_WRITE);
        assert_eq!(be.poll_oneoff(&subs[..poll::SUB_SIZE / 2]), Err(28));
        // the wasi:sockets TCP ops forward to the new table entries
        assert_eq!(be.sock_tcp_create(1), Ok(64));
        assert_eq!(be.sock_tcp_create(2), Err(28));
        assert_eq!(be.sock_tcp_connect(64, &[10, 0, 2, 2], 18084), Ok(()));
        assert_eq!(be.sock_tcp_connect(64, &[10, 0, 2, 3], 18084), Err(28));
        assert_eq!(be.sock_tcp_connect(9, &[10, 0, 2, 2], 18084), Err(8));
        assert_eq!(be.sock_tcp_listen(64, 2223, 1), Ok(()));
        assert_eq!(be.sock_tcp_listen(64, 2224, 1), Err(8));
        assert_eq!(be.sock_tcp_accept(64), Ok(65));
        assert_eq!(be.sock_tcp_accept(9), Err(8));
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
    extern "C" fn mock_code_alloc(_size: usize) -> *mut u8 {
        core::ptr::null_mut()
    }
    extern "C" fn mock_code_protect(_base: *mut u8, _size: usize) {}
    extern "C" fn mock_code_free(_base: *mut u8, _size: usize) {}
    extern "C" fn mock_fb_size() -> u32 {
        0
    }
    extern "C" fn mock_fb_dims() -> u64 {
        0
    }
    extern "C" fn mock_fb_flush(_src: *const u8, _len: u32) -> u32 {
        crate::wasi::errno::NOSYS
    }

    fn full_ops() -> MoosWASMOps {
        let w = mock_ops();
        MoosWASMOps {
            version: MOOS_WASM_OPS_VERSION,
            alloc: mock_alloc,
            dealloc: mock_dealloc,
            code_alloc: mock_code_alloc,
            code_protect: mock_code_protect,
            code_free: mock_code_free,
            wasi: w,
            moos: MoosWASMMoosOps {
                version: MOOS_OPS_VERSION,
                fb_size: mock_fb_size,
                fb_dims: mock_fb_dims,
                fb_flush: mock_fb_flush,
            },
        }
    }

    // (module (func (export "add") (param i32 i32) (result i32)
    //   local.get 0 local.get 1 i32.add))
    const ADD_WASM: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x07, 0x01, 0x60, 0x02, 0x7f, 0x7f,
        0x01, 0x7f, 0x03, 0x02, 0x01, 0x00, 0x07, 0x07, 0x01, 0x03, 0x61, 0x64, 0x64, 0x00, 0x00,
        0x0a, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6a, 0x0b,
    ];

    #[test]
    fn ctx_load_instantiate_invoke() {
        let ops = full_ops();
        unsafe {
            let ctx = moos_wasm_ctx_create(&ops as *const _);
            assert!(!ctx.is_null());
            let m = moos_wasm_module_load(ctx, ADD_WASM.as_ptr(), ADD_WASM.len());
            assert!(!m.is_null(), "load failed: {}", last_error_str(ctx));
            let inst = moos_wasm_instantiate(ctx, m);
            assert!(!inst.is_null());
            let name = b"add";
            let args = [
                MoosWASMVal {
                    tag: VAL_TAG_I32,
                    payload: 2,
                },
                MoosWASMVal {
                    tag: VAL_TAG_I32,
                    payload: 3,
                },
            ];
            let mut rets = [MoosWASMVal { tag: 0, payload: 0 }; 4];
            let rc = moos_wasm_invoke(
                ctx,
                inst,
                name.as_ptr(),
                name.len(),
                args.as_ptr(),
                args.len(),
                rets.as_mut_ptr(),
                rets.len(),
            );
            assert_eq!(rc, 0);
            assert_eq!(rets[0].tag, VAL_TAG_I32);
            assert_eq!(rets[0].payload, 5);
            moos_wasm_instance_free(inst);
            moos_wasm_module_free(m);
            moos_wasm_ctx_destroy(ctx);
        }
    }

    #[test]
    fn ctx_bad_module_reports_error() {
        let ops = full_ops();
        unsafe {
            let ctx = moos_wasm_ctx_create(&ops as *const _);
            let bad = [0x00, 0x61, 0x73, 0x6d, 0x02];
            let m = moos_wasm_module_load(ctx, bad.as_ptr(), bad.len());
            assert!(m.is_null());
            assert!(last_error_str(ctx).contains("decode"));
            moos_wasm_ctx_destroy(ctx);
        }
    }

    #[test]
    fn ctx_invoke_unknown_export() {
        let ops = full_ops();
        unsafe {
            let ctx = moos_wasm_ctx_create(&ops as *const _);
            let m = moos_wasm_module_load(ctx, ADD_WASM.as_ptr(), ADD_WASM.len());
            let inst = moos_wasm_instantiate(ctx, m);
            let mut rets = [MoosWASMVal { tag: 0, payload: 0 }; 1];
            let name = b"nope";
            let rc = moos_wasm_invoke(
                ctx,
                inst,
                name.as_ptr(),
                name.len(),
                core::ptr::null(),
                0,
                rets.as_mut_ptr(),
                1,
            );
            assert_eq!(rc, -1);
            assert!(last_error_str(ctx).contains("unknown export"));
            moos_wasm_instance_free(inst);
            moos_wasm_module_free(m);
            moos_wasm_ctx_destroy(ctx);
        }
    }

    #[test]
    fn kernel_wasi_read_errno() {
        let mut ops = mock_ops();
        ops.read = mock_read_err;
        let mut be = unsafe { KernelWASI::new(&ops as *const _) };
        let mut buf = [0u8; 4];
        assert_eq!(be.read(9, &mut buf), Err(8));
    }
}
