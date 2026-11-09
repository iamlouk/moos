//! WASI `wasi_snapshot_preview1` host layer.
//!
//! The preview1 functions are an OPS TABLE keyed by import name (no
//! if/else dispatch on names); each op executes against a [`WasiBackend`]
//! the embedder provides (host tool: std IO; kernel: moosk syscalls), so
//! preview2 can be added alongside later without touching this table's
//! shape. Guest memory is accessed with bounds checks — a bad pointer is
//! `EFAULT`, not a trap.

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::interp::{Instance, Val};
use crate::Error;

/// The preview1 import module name.
pub const P1_MODULE: &str = "wasi_snapshot_preview1";

/// preview1 errno values (subset we emit).
pub mod errno {
    pub const SUCCESS: u32 = 0;
    pub const FAULT: u32 = 21; // EFAULT: bad guest pointer
    pub const INVAL: u32 = 28; // EINVAL
    pub const NOSYS: u32 = 52; // ENOSYS: unsupported op
}

/// One preview1 host function, looked up by import name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasiOp {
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
static OPS: &[(&str, WasiOp)] = &[
    ("proc_exit", WasiOp::ProcExit),
    ("fd_write", WasiOp::FdWrite),
    ("fd_read", WasiOp::FdRead),
    ("fd_close", WasiOp::FdClose),
    ("fd_seek", WasiOp::FdSeek),
    ("clock_time_get", WasiOp::ClockTimeGet),
    ("random_get", WasiOp::RandomGet),
    ("args_get", WasiOp::ArgsGet),
    ("args_sizes_get", WasiOp::ArgsSizesGet),
    ("environ_get", WasiOp::EnvironGet),
    ("environ_sizes_get", WasiOp::EnvironSizesGet),
];

pub fn wasi_op(name: &str) -> WasiOp {
    OPS.iter()
        .find(|(n, _)| *n == name)
        .map(|(_, op)| *op)
        .unwrap_or(WasiOp::Enosys)
}

/// Embedder-provided IO/syscall backend for the WASI host calls.
pub trait WasiBackend {
    /// Write `buf` to `fd`; returns an errno (0 = ok).
    fn write(&mut self, fd: u32, buf: &[u8]) -> u32;
    /// Read into `buf` from `fd`; returns an errno (0 = ok).
    fn read(&mut self, fd: u32, buf: &mut [u8]) -> u32;
    fn close(&mut self, fd: u32) -> u32;
    /// Seek; on success stores the new offset and returns 0.
    fn seek(&mut self, fd: u32, offset: i64, whence: u8, new_offset: &mut u64) -> u32;
    /// Nanoseconds since the epoch for `clock_id` (0 = realtime).
    fn now_nanos(&mut self, clock_id: u32) -> u64;
    fn random(&mut self, buf: &mut [u8]);
    fn args(&self) -> Vec<Vec<u8>>;
    fn environ(&self) -> Vec<Vec<u8>>;
}

/// Shared backend handle (the store owns one; each WASI import clones the Rc).
pub type SharedBackend = Rc<RefCell<dyn WasiBackend>>;

// ----- guest memory helpers (bad pointer -> EFAULT, never a trap) --------

fn mem_slice(inst: &Instance, addr: u32, len: u32) -> Option<Vec<u8>> {
    let mems = inst.mems.borrow();
    let mem = mems.first()?;
    let end = addr as u64 + len as u64;
    if end > mem.data.len() as u64 {
        return None;
    }
    Some(mem.data[addr as usize..end as usize].to_vec())
}

fn mem_write(inst: &Instance, addr: u32, bytes: &[u8]) -> bool {
    let mut mems = inst.mems.borrow_mut();
    let Some(mem) = mems.first_mut() else {
        return false;
    };
    let end = addr as u64 + bytes.len() as u64;
    if end > mem.data.len() as u64 {
        return false;
    }
    mem.data[addr as usize..end as usize].copy_from_slice(bytes);
    true
}

fn rd_u32(inst: &Instance, addr: u32) -> Option<u32> {
    let b = mem_slice(inst, addr, 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn wr_u32(inst: &Instance, addr: u32, v: u32) -> bool {
    mem_write(inst, addr, &v.to_le_bytes())
}

fn wr_u64(inst: &Instance, addr: u32, v: u64) -> bool {
    mem_write(inst, addr, &v.to_le_bytes())
}

fn pop_i32(stack: &mut crate::interp::Stack) -> i32 {
    match stack.pop() {
        Some(Val::I32(v)) => v,
        _ => unreachable!("validated wasi signature"),
    }
}

fn push_i32(stack: &mut crate::interp::Stack, v: i32) {
    stack.push(Val::I32(v));
}

/// Execute one preview1 host call. Args are popped from `stack` (in
/// signature order) and results pushed back; `proc_exit` unwinds with
/// [`Error::Exit`].
pub fn call(
    op: WasiOp,
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WasiBackend,
) -> Result<(), Error> {
    use errno::*;
    match op {
        WasiOp::ProcExit => {
            let code = pop_i32(stack);
            return Err(Error::Exit(code as u32));
        }
        WasiOp::FdWrite => {
            let outp = pop_i32(stack) as u32;
            let niov = pop_i32(stack) as u32;
            let iovs = pop_i32(stack) as u32;
            let fd = pop_i32(stack) as u32;
            let mut total: u32 = 0;
            for i in 0..niov {
                let (Some(base), Some(len)) = (
                    rd_u32(inst, iovs + i * 8),
                    rd_u32(inst, iovs + i * 8 + 4),
                ) else {
                    push_i32(stack, FAULT as i32);
                    return Ok(());
                };
                if len == 0 {
                    continue;
                }
                let Some(buf) = mem_slice(inst, base, len) else {
                    push_i32(stack, FAULT as i32);
                    return Ok(());
                };
                let e = be.write(fd, &buf);
                if e != SUCCESS {
                    push_i32(stack, e as i32);
                    return Ok(());
                }
                total = total.wrapping_add(len);
            }
            if !wr_u32(inst, outp, total) {
                push_i32(stack, FAULT as i32);
                return Ok(());
            }
            push_i32(stack, SUCCESS as i32);
        }
        WasiOp::FdRead => {
            let outp = pop_i32(stack) as u32;
            let niov = pop_i32(stack) as u32;
            let iovs = pop_i32(stack) as u32;
            let fd = pop_i32(stack) as u32;
            let mut total: u32 = 0;
            for i in 0..niov {
                let (Some(base), Some(len)) = (
                    rd_u32(inst, iovs + i * 8),
                    rd_u32(inst, iovs + i * 8 + 4),
                ) else {
                    push_i32(stack, FAULT as i32);
                    return Ok(());
                };
                if len == 0 {
                    continue;
                }
                let mut buf = alloc::vec![0u8; len as usize];
                let e = be.read(fd, &mut buf);
                if e != SUCCESS {
                    push_i32(stack, e as i32);
                    return Ok(());
                }
                if !mem_write(inst, base, &buf) {
                    push_i32(stack, FAULT as i32);
                    return Ok(());
                }
                total = total.wrapping_add(len);
            }
            if !wr_u32(inst, outp, total) {
                push_i32(stack, FAULT as i32);
                return Ok(());
            }
            push_i32(stack, SUCCESS as i32);
        }
        WasiOp::FdClose => {
            let fd = pop_i32(stack) as u32;
            push_i32(stack, be.close(fd) as i32);
        }
        WasiOp::FdSeek => {
            let newp = pop_i32(stack) as u32;
            let whence = pop_i32(stack) as u8;
            let offset = pop_i32(stack);
            let fd = pop_i32(stack) as u32;
            let mut new_offset: u64 = 0;
            let e = be.seek(fd, offset as i64, whence, &mut new_offset);
            if e == SUCCESS && !wr_u64(inst, newp, new_offset) {
                push_i32(stack, FAULT as i32);
                return Ok(());
            }
            push_i32(stack, e as i32);
        }
        WasiOp::ClockTimeGet => {
            let timep = pop_i32(stack) as u32;
            let _precision = pop_i32(stack);
            let clock_id = pop_i32(stack) as u32;
            let nanos = be.now_nanos(clock_id);
            if !wr_u64(inst, timep, nanos) {
                push_i32(stack, FAULT as i32);
                return Ok(());
            }
            push_i32(stack, SUCCESS as i32);
        }
        WasiOp::RandomGet => {
            let len = pop_i32(stack) as u32;
            let ptr = pop_i32(stack) as u32;
            let mut buf = alloc::vec![0u8; len as usize];
            be.random(&mut buf);
            if !mem_write(inst, ptr, &buf) {
                push_i32(stack, FAULT as i32);
                return Ok(());
            }
            push_i32(stack, SUCCESS as i32);
        }
        WasiOp::ArgsSizesGet => {
            let bufsz = pop_i32(stack) as u32;
            let argc = pop_i32(stack) as u32;
            let args = be.args();
            let n = args.len() as u32;
            let bytes: u32 = args.iter().map(|a| a.len() as u32 + 1).sum();
            if !wr_u32(inst, argc, n) || !wr_u32(inst, bufsz, bytes) {
                push_i32(stack, FAULT as i32);
                return Ok(());
            }
            push_i32(stack, SUCCESS as i32);
        }
        WasiOp::ArgsGet => {
            let bufp = pop_i32(stack) as u32;
            let argv = pop_i32(stack) as u32;
            let args = be.args();
            let mut off = bufp;
            for (i, a) in args.iter().enumerate() {
                if !wr_u32(inst, argv + i as u32 * 4, off) {
                    push_i32(stack, FAULT as i32);
                    return Ok(());
                }
                if !mem_write(inst, off, a) || !mem_write(inst, off + a.len() as u32, &[0]) {
                    push_i32(stack, FAULT as i32);
                    return Ok(());
                }
                off += a.len() as u32 + 1;
            }
            push_i32(stack, SUCCESS as i32);
        }
        WasiOp::EnvironSizesGet => {
            let bufsz = pop_i32(stack) as u32;
            let count = pop_i32(stack) as u32;
            let env = be.environ();
            let n = env.len() as u32;
            let bytes: u32 = env.iter().map(|a| a.len() as u32 + 1).sum();
            if !wr_u32(inst, count, n) || !wr_u32(inst, bufsz, bytes) {
                push_i32(stack, FAULT as i32);
                return Ok(());
            }
            push_i32(stack, SUCCESS as i32);
        }
        WasiOp::EnvironGet => {
            let bufp = pop_i32(stack) as u32;
            let argv = pop_i32(stack) as u32;
            let env = be.environ();
            let mut off = bufp;
            for (i, a) in env.iter().enumerate() {
                if !wr_u32(inst, argv + i as u32 * 4, off) {
                    push_i32(stack, FAULT as i32);
                    return Ok(());
                }
                if !mem_write(inst, off, a) || !mem_write(inst, off + a.len() as u32, &[0]) {
                    push_i32(stack, FAULT as i32);
                    return Ok(());
                }
                off += a.len() as u32 + 1;
            }
            push_i32(stack, SUCCESS as i32);
        }
        WasiOp::Enosys => {
            push_i32(stack, NOSYS as i32);
        }
    }
    Ok(())
}
