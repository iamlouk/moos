//! Kernel glue (feature `kernel`): the embedder-provided allocator + panic
//! handler and the ops-table-driven WASI backend — the only pieces of the

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::ffi::{c_char, c_void, CStr};
use core::ptr;
#[cfg(all(feature = "kernel", not(test)))]
use core::sync::atomic::{AtomicPtr, Ordering};

use crate::binary::Module;
use crate::interp::{Instance, Store, Val};
use crate::wasi::WASIBackend;

/// Engine version string (NUL-terminated).
#[no_mangle]
pub extern "C" fn moos_wasm_version() -> *const core::ffi::c_char {
    concat!("moos-wasm ", env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const core::ffi::c_char
}

/// Version of the [`MoosWASMWASIOps`] table layout.
pub const WASI_OPS_VERSION: u32 = 1;
pub const MOOS_OPS_VERSION: u32 = 1;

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
    #[cfg(feature = "kernel")]
    fn fb_dims(&self) -> u64 {
        match current_ops() {
            Some(o) => unsafe { (o.moos.fb_dims)() },
            None => 0,
        }
    }
    #[cfg(feature = "kernel")]
    fn fb_size(&self) -> u32 {
        match current_ops() {
            Some(o) => unsafe { (o.moos.fb_size)() },
            None => 0,
        }
    }
    #[cfg(feature = "kernel")]
    fn fb_flush(&mut self, src: &[u8]) -> u32 {
        match current_ops() {
            Some(o) => unsafe { (o.moos.fb_flush)(src.as_ptr(), src.len() as u32) },
            None => crate::wasi::errno::NOSYS,
        }
    }
}

pub const MOOS_WASM_OPS_VERSION: u32 = 2;

static EMPTY_CSTR: &[u8] = b"\0";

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

fn set_last_error(ctx: &MoosWASMCtx, err: *mut c_char, cap: usize, msg: &str) {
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
    *ctx.last_error.borrow_mut() = v;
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

/// NUL-terminated last error of `ctx` (empty string if none).
/// # Safety
/// `ctx` must be live.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_ctx_last_error(ctx: *const MoosWASMCtx) -> *const c_char {
    let v = ctx.as_ref().unwrap().last_error.borrow();
    if v.is_empty() {
        return EMPTY_CSTR.as_ptr() as *const c_char;
    }
    v.as_ptr() as *const c_char
}

/// Decode + validate a module. Returns null on error (message in `err`).
/// # Safety
/// raw pointers must be valid for the call.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_module_load(
    ctx: *mut MoosWASMCtx,
    bytes: *const u8,
    len: usize,
    err: *mut c_char,
    err_cap: usize,
) -> *mut MoosWASMModule {
    let ctx = &mut *ctx;
    let slice = core::slice::from_raw_parts(bytes, len);
    match crate::binary::decode(slice).and_then(|m| crate::validate::validate(&m).map(|_| m)) {
        Ok(m) => Box::into_raw(Box::new(MoosWASMModule(Rc::new(m)))),
        Err(e) => {
            set_last_error(ctx, err, err_cap, &alloc::format!("{}", e));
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
    err: *mut c_char,
    err_cap: usize,
) -> *mut MoosWASMInstance {
    let ctx = &mut *ctx;
    match ctx.store.instantiate((*m).0.clone()) {
        Ok(inst) => Box::into_raw(Box::new(MoosWASMInstance(inst))),
        Err(e) => {
            set_last_error(ctx, err, err_cap, &alloc::format!("{}", e));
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

/// Invoke export `name`. Returns 0 on success (results in `rets`),
/// -1 on trap/error (message in `err`), or the `proc_exit` code.
/// # Safety
/// raw pointers valid for the call.
#[no_mangle]
pub unsafe extern "C" fn moos_wasm_invoke(
    ctx: *mut MoosWASMCtx,
    inst: *const MoosWASMInstance,
    name: *const c_char,
    args: *const MoosWASMVal,
    nargs: usize,
    rets: *mut MoosWASMVal,
    rets_cap: usize,
    err: *mut c_char,
    err_cap: usize,
) -> i32 {
    let ctx = &mut *ctx;
    let name = CStr::from_ptr(name).to_str().unwrap_or("");
    let arg_slice: &[MoosWASMVal] = if args.is_null() {
        &[]
    } else {
        core::slice::from_raw_parts(args, nargs)
    };
    let args: Vec<Val> = arg_slice.iter().map(|v| Val::from(*v)).collect();
    match ctx.store.invoke_export(&(*inst).0, name, &args) {
        Ok(results) => {
            for (i, r) in results.iter().enumerate() {
                if i < rets_cap {
                    *rets.add(i) = MoosWASMVal::from(*r);
                }
            }
            0
        }
        Err(crate::Error::Exit(code)) => code as i32,
        Err(e) => {
            set_last_error(ctx, err, err_cap, &alloc::format!("{}", e));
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
    name: *const c_char,
    out: *mut MoosWASMVal,
    err: *mut c_char,
    err_cap: usize,
) -> i32 {
    let ctx = &mut *ctx;
    let name = CStr::from_ptr(name).to_str().unwrap_or("");
    match ctx.store.get_global_export(&(*inst).0, name) {
        Ok(v) => {
            *out = MoosWASMVal::from(v);
            0
        }
        Err(e) => {
            set_last_error(ctx, err, err_cap, &alloc::format!("{}", e));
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
    name: *const c_char,
    v: MoosWASMVal,
    err: *mut c_char,
    err_cap: usize,
) -> i32 {
    let ctx = &mut *ctx;
    let name = CStr::from_ptr(name).to_str().unwrap_or("");
    match ctx.store.set_global_export(&(*inst).0, name, Val::from(v)) {
        Ok(()) => 0,
        Err(e) => {
            set_last_error(ctx, err, err_cap, &alloc::format!("{}", e));
            -1
        }
    }
}

// The allocator + panic handler only exist in real kernel builds; under the
// host test harness (std) they would clash with std's own.
#[cfg(all(feature = "kernel", not(test)))]
mod imp {
    use core::alloc::{GlobalAlloc, Layout};
    use core::ffi::{c_char, c_void};
    use core::sync::atomic::Ordering;

    use super::OPS_PTR;
    use core::fmt::Write;
    use core::panic::PanicInfo;

    extern "C" {
        fn moos_wasm_kmalloc(size: usize, align: usize) -> *mut c_void;
        fn moos_wasm_kfree(ptr: *mut c_void);
        fn moos_wasm_kpanic(msg: *const c_char) -> !;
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
                let _ = write!(w, "moos-wasm panic at {}:{}: ", loc.file(), loc.line());
            }
            None => {
                let _ = write!(w, "moos-wasm panic: ");
            }
        }
        let _ = write!(w, "{}", info.message());
        let _ = write!(w, "\n");
        unsafe { moos_wasm_kpanic(w.buf.as_ptr() as *const c_char) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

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
            let mut err = [0i8; 256];
            let m = moos_wasm_module_load(
                ctx,
                ADD_WASM.as_ptr(),
                ADD_WASM.len(),
                err.as_mut_ptr(),
                err.len(),
            );
            assert!(
                !m.is_null(),
                "load failed: {}",
                CStr::from_ptr(err.as_ptr()).to_str().unwrap()
            );
            let inst = moos_wasm_instantiate(ctx, m, err.as_mut_ptr(), err.len());
            assert!(!inst.is_null());
            let name = c"add".as_ptr();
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
                name,
                args.as_ptr(),
                args.len(),
                rets.as_mut_ptr(),
                rets.len(),
                err.as_mut_ptr(),
                err.len(),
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
            let mut err = [0i8; 256];
            let bad = [0x00, 0x61, 0x73, 0x6d, 0x02];
            let m =
                moos_wasm_module_load(ctx, bad.as_ptr(), bad.len(), err.as_mut_ptr(), err.len());
            assert!(m.is_null());
            assert!(CStr::from_ptr(err.as_ptr())
                .to_str()
                .unwrap()
                .contains("decode"));
            let last = moos_wasm_ctx_last_error(ctx);
            assert!(!last.is_null());
            moos_wasm_ctx_destroy(ctx);
        }
    }

    #[test]
    fn ctx_invoke_unknown_export() {
        let ops = full_ops();
        unsafe {
            let ctx = moos_wasm_ctx_create(&ops as *const _);
            let mut err = [0i8; 256];
            let m = moos_wasm_module_load(
                ctx,
                ADD_WASM.as_ptr(),
                ADD_WASM.len(),
                err.as_mut_ptr(),
                err.len(),
            );
            let inst = moos_wasm_instantiate(ctx, m, err.as_mut_ptr(), err.len());
            let mut rets = [MoosWASMVal { tag: 0, payload: 0 }; 1];
            let rc = moos_wasm_invoke(
                ctx,
                inst,
                c"nope".as_ptr(),
                core::ptr::null(),
                0,
                rets.as_mut_ptr(),
                1,
                err.as_mut_ptr(),
                err.len(),
            );
            assert_eq!(rc, -1);
            assert!(CStr::from_ptr(err.as_ptr())
                .to_str()
                .unwrap()
                .contains("unknown export"));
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
