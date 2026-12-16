//! nostd user-space runtime (feature `user`), linked into every moosk Rust
//! user ELF: the `_start` entry (same stack ABI as user/crt0.S: sp points at
//! argc, then argv[] as 16-byte StrRef pairs terminated by {0,0}), a panic
//! handler that reports on stderr, and the free-list global allocator over
//! the moosk mmap/munmap syscalls. The binary crate provides `moos_rs_main`.

use core::arch::global_asm;
use core::fmt::{self, Write};
use core::panic::PanicInfo;

use crate::freelist::{FreeList, SYS_BACKEND};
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

#[global_allocator]
static ALLOC: FreeList = FreeList::new(SYS_BACKEND);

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
