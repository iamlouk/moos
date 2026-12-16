//! nostd user-space runtime (feature `user`), linked into every moosk Rust
//! user ELF: the `_start` entry (same stack ABI as user/crt0.S: sp points at
//! argc, then argv[] as 16-byte StrRef pairs terminated by {0,0}), a panic
//! handler that reports on stderr, and a global allocator over the moosk
//! mmap syscall. The binary crate provides `moos_rs_main`.

use alloc::alloc::{GlobalAlloc, Layout};
use core::arch::global_asm;
use core::fmt::{self, Write};
use core::panic::PanicInfo;

use crate::syscall::{self, StrRef};

// The guest entry point, called by the kernel with sp at the argv block;
// implemented by the binary crate. Referenced by name from the
// global_asm! entries below, which rustc's dead-code lint cannot see.
#[allow(dead_code)]
extern "C" {
    fn moos_rs_main(argc: i64, argv: *const StrRef) -> i64;
}

// Same per-arch entry as user/crt0.S: derive (argc, argv) from sp, call
// moos_rs_main, exit with its return value (MOOSK_SYS_EXIT = 2).
#[cfg(target_arch = "riscv64")]
global_asm!(
    ".section .text.init",
    ".globl _start",
    "_start:",
    "  ld      a0, 0(sp)",
    "  addi    a1, sp, 8",
    "  call    moos_rs_main",
    "  li      a7, 2",
    "  ecall",
    "1: wfi",
    "  j 1b",
);

#[cfg(target_arch = "aarch64")]
global_asm!(
    ".section .text.init",
    ".globl _start",
    "_start:",
    "  ldr     w0, [sp]",
    "  add     x1, sp, #8",
    "  bl      moos_rs_main",
    "  mov     w8, #2",
    "  svc     #0",
    "1: wfi",
    "  b 1b",
);

#[cfg(target_arch = "x86_64")]
global_asm!(
    ".section .text.init",
    ".globl _start",
    "_start:",
    "  mov     rdi, [rsp]",
    "  lea     rsi, [rsp + 8]",
    "  call    moos_rs_main",
    "  mov     rdi, rax",
    "  mov     rax, 2",
    "  int     0x80",
    "1: hlt",
    "  jmp 1b",
);

/// Bump allocator over anonymous mmap chunks (the only heap syscall moosk
/// has — there is no munmap, so dealloc is a no-op and memory is never
/// returned to the kernel; fine for short-lived user tasks).
struct MmapAlloc {
    head: core::cell::UnsafeCell<*mut u8>,
    left: core::cell::UnsafeCell<usize>,
}

unsafe impl Sync for MmapAlloc {}

/// Chunk size for one mmap; allocations larger than this get their own map.
const CHUNK: usize = 256 * 1024;

impl MmapAlloc {
    const fn new() -> Self {
        MmapAlloc {
            head: core::cell::UnsafeCell::new(core::ptr::null_mut()),
            left: core::cell::UnsafeCell::new(0),
        }
    }

    fn alloc_chunk(&self, size: usize) -> *mut u8 {
        let len = size.max(CHUNK).max(4096);
        match syscall::mmap(
            len,
            syscall::PROT_READ | syscall::PROT_WRITE,
            syscall::MAP_ANON,
        ) {
            Ok(p) => p,
            Err(_) => core::ptr::null_mut(),
        }
    }
}

unsafe impl GlobalAlloc for MmapAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let align = l.align().max(16);
        let size = l.size().max(1).next_multiple_of(align);
        let head = unsafe { &mut *self.head.get() };
        let left = unsafe { &mut *self.left.get() };
        if *left < size {
            let chunk = size.max(CHUNK).max(4096);
            let p = self.alloc_chunk(size);
            if p.is_null() {
                return core::ptr::null_mut();
            }
            *head = p;
            *left = chunk;
        }
        let p = *head;
        *head = unsafe { p.add(size) };
        *left -= size;
        p
    }

    unsafe fn dealloc(&self, _p: *mut u8, _l: Layout) {
        // no munmap syscall exists; the chunk is reclaimed when the task's
        // address space is torn down
    }
}

#[global_allocator]
static ALLOC: MmapAlloc = MmapAlloc::new();

struct PanicBuf<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl Write for PanicBuf<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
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
            let _ = write!(w, "moos-rs panic at {}:{}: ", loc.file(), loc.line());
        }
        None => {
            let _ = write!(w, "moos-rs panic: ");
        }
    }
    let _ = write!(w, "{}", info.message());
    let _ = write!(w, "\n");
    let _ = syscall::write(2, &w.buf[..w.len]);
    syscall::exit(1)
}
