//! Kernel glue (feature `kernel`): the embedder-provided allocator + panic
//! handler and the ops-table-driven WASI backend — the only pieces of the
//! crate that touch the outside world; the interp/JIT stay pure nostd+alloc.
//! The extern "C" shims are defined by the thin kernel-side wrapper
//! (kernel/wasm.cc). ffi.rs (ctx handle, step 3) embeds `MoosWasmWasiOps`.

use alloc::vec::Vec;

use crate::wasi::WasiBackend;

/// Version of the [`MoosWasmWasiOps`] table layout.
pub const WASI_OPS_VERSION: u32 = 1;

/// Versioned WASI ops table filled in by the kernel and handed to the engine.
/// All errnos are WASI errno values (0 = success); `read` returns the byte
/// count >= 0 or `-errno`.
#[repr(C)]
pub struct MoosWasmWasiOps {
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
pub struct KernelWasi {
    ops: *const MoosWasmWasiOps,
}

impl KernelWasi {
    /// # Safety
    /// `ops` must point to a live `MoosWasmWasiOps` with
    /// `version == WASI_OPS_VERSION` that outlives the engine.
    pub unsafe fn new(ops: *const MoosWasmWasiOps) -> Self {
        assert!(!ops.is_null());
        assert!(unsafe { (*ops).version } == WASI_OPS_VERSION);
        KernelWasi { ops }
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

impl WasiBackend for KernelWasi {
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
}

// The allocator + panic handler only exist in real kernel builds; under the
// host test harness (std) they would clash with std's own.
#[cfg(all(feature = "kernel", not(test)))]
mod imp {
    use core::alloc::{GlobalAlloc, Layout};
    use core::ffi::{c_char, c_void};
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
            unsafe { moos_wasm_kmalloc(l.size(), l.align().max(16)) as *mut u8 }
        }
        unsafe fn dealloc(&self, p: *mut u8, _l: Layout) {
            unsafe { moos_wasm_kfree(p as *mut c_void) }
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

    fn mock_ops() -> MoosWasmWasiOps {
        MoosWasmWasiOps {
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
        let mut be = unsafe { KernelWasi::new(&ops as *const _) };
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

    #[test]
    fn kernel_wasi_read_errno() {
        let mut ops = mock_ops();
        ops.read = mock_read_err;
        let mut be = unsafe { KernelWasi::new(&ops as *const _) };
        let mut buf = [0u8; 4];
        assert_eq!(be.read(9, &mut buf), Err(8));
    }
}
