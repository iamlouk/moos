//! Kernel glue (feature `kernel`): the embedder-provided allocator + panic
//! handler — the only pieces of the crate that touch the outside world; the
//! interp/JIT stay pure nostd+alloc. The extern "C" shims are defined by the
//! thin kernel-side wrapper (kernel/wasm.cc). WASI ops wiring lands with the
//! ops struct in ffi.rs.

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
