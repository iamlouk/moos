//! WASI preview 2 host layer (pragmatic surface for core-module guests):
//! an ops table keyed by (module, import name) over the wasip2 interface
//! names. The full component model is OUT of scope — resources are plain
//! i32 fds, list/result types are flattened to the preview1-style wire
//! shapes (explicit out-pointers), so both previews share one backend and
//! one implementation (wasi.rs).
//!
//! Accepted module names are the wasip2 interface names, with or without
//! the `@0.2.x` version suffix (e.g. `wasi:cli/args@0.2.0` and
//! `wasi:cli/args` both resolve).

use crate::binary::ValType;
use crate::interp::{Instance, Val};
use crate::wasi::{self, WASIBackend};
use crate::Error;

/// The wasip2 interface module names (version suffix stripped on lookup).
pub mod module {
    pub const EXIT: &str = "wasi:cli/exit";
    pub const ARGS: &str = "wasi:cli/args";
    pub const ENVIRON: &str = "wasi:cli/environ";
    pub const STDIO: &str = "wasi:cli/stdio";
    pub const WALL_CLOCK: &str = "wasi:clocks/wall-clock";
    pub const MONO_CLOCK: &str = "wasi:clocks/monotonic-clock";
    pub const RANDOM: &str = "wasi:random/random";
    pub const FILESYSTEM: &str = "wasi:filesystem/filesystem";
    pub const POLL: &str = "wasi:io/poll";
    pub const SOCKETS_INSTANCE: &str = "wasi:sockets/instance";
    pub const SOCKETS_NETWORK: &str = "wasi:sockets/network";
    pub const SOCKETS_IP_NAME_LOOKUP: &str = "wasi:sockets/ip-name-lookup";
    pub const SOCKETS_TCP: &str = "wasi:sockets/tcp";
    pub const SOCKETS_TCP_CREATE: &str = "wasi:sockets/tcp-create-socket";
}

/// All known p2 module names (unversioned spelling).
static MODULES: &[&str] = &[
    module::EXIT,
    module::ARGS,
    module::ENVIRON,
    module::STDIO,
    module::WALL_CLOCK,
    module::MONO_CLOCK,
    module::RANDOM,
    module::FILESYSTEM,
    module::POLL,
    module::SOCKETS_INSTANCE,
    module::SOCKETS_NETWORK,
    module::SOCKETS_IP_NAME_LOOKUP,
    module::SOCKETS_TCP,
    module::SOCKETS_TCP_CREATE,
];

/// fd of the preopen directory (the guest-visible root, "/" in-kernel).
pub const PREOPEN_FD: u32 = 3;
/// First fd handed out for opened files (0-2 = stdio, 3 = preopen).
pub const FIRST_FILE_FD: u32 = 4;

/// Clock resolution reported by `resolution()`: 1 ms, the granularity of
/// the kernel's uptime clock.
pub const CLOCK_RESOLUTION_NS: u64 = 1_000_000;

/// clock ids passed to [`WASIBackend::now_nanos`]: wall-clock = realtime,
/// monotonic-clock = monotonic (preview1's 0/1).
pub const CLOCK_REALTIME: u32 = 0;
pub const CLOCK_MONOTONIC: u32 = 1;

/// wasip2 `oflags` for path-open.
pub mod oflags {
    pub const CREAT: u32 = 1;
    /// cbindgen:ignore
    pub const DIRECTORY: u32 = 2;
    pub const EXCL: u32 = 4;
    pub const TRUNC: u32 = 8;
}

/// wasip2 `rights` bits honored by path-open (the rest are ignored in this
/// capability-free pragmatic surface).
pub mod rights {
    pub const FD_READ: u64 = 1 << 1;
    pub const FD_WRITE: u64 = 1 << 6;
}

/// wasip2 `lookupflags` for path-filestat-get (the only flag; there are no
/// symlinks in this surface, so it changes nothing).
pub mod lookupflags {
    pub const SYMLINK_FOLLOW: u32 = 1;
}

/// Byte size of the fixed part of a wasip2 `dirent` in guest memory:
/// d_next u64 @0, d_type u8 @8, d_namlen u64 @16, then the name (no NUL).
pub const DIRENT_SIZE: u32 = 24;
/// Offset of the d_type byte inside a dirent.
pub const DIRENT_TYPE_OFF: u32 = 8;
/// Offset of the d_namlen u64 inside a dirent.
pub const DIRENT_NAMLEN_OFF: u32 = 16;

/// One preview2 host function, looked up by (module, import name).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WASI2Op {
    /// wasi:cli/exit: exit(code)
    Exit,
    /// wasi:cli/stdio: stdin/stdout/stderr() -> fd
    Stdin,
    Stdout,
    Stderr,
    /// wasi:cli/args: args-sizes-get(argc-ptr, bufsz-ptr) / args-get(argv, buf)
    ArgsSizesGet,
    ArgsGet,
    /// wasi:cli/environ: environ-sizes-get / environ-get
    EnvironSizesGet,
    EnvironGet,
    /// wasi:clocks/wall-clock: now() / resolution() -> i64 ns
    WallNow,
    WallResolution,
    /// wasi:clocks/monotonic-clock: now() / resolution()
    MonoNow,
    MonoResolution,
    /// wasi:random/random: get-random-bytes(ptr, len) -> errno,
    /// get-random-u64() -> i64
    GetRandomBytes,
    GetRandomU64,
    /// wasi:filesystem/filesystem: fd-read/fd-write/fd-close/fd-seek
    /// (same wire shapes as preview1)
    FdRead,
    FdWrite,
    FdClose,
    FdSeek,
    /// wasi:filesystem/filesystem: path-open(dirfd, dirflags, path-ptr,
    /// path-len, oflags, rights-base, rights-inheriting, fdflags, out-fd)
    PathOpen,
    /// fd-readdir(fd, buf, buf-len, cookie, buf-used-out) -> errno
    FdReaddir,
    /// fd-filestat-get(fd, filestat-out) / path-filestat-get(dirfd, flags,
    /// path-ptr, path-len, filestat-out) -> errno
    FdFilestatGet,
    PathFilestatGet,
    /// fd-filestat-set-size(fd, size) -> errno
    FdFilestatSetSize,
    /// path-create-directory / path-unlink-file / path-remove-directory
    /// (dirfd, path-ptr, path-len) -> errno
    PathCreateDirectory,
    PathUnlinkFile,
    PathRemoveDirectory,
    /// path-rename(old-dirfd, old-ptr, old-len, new-dirfd, new-ptr, new-len)
    PathRename,
    /// wasi:io/poll: poll-oneoff(in, out, nsubscriptions, nevents-out) -> errno
    PollOneoff,
    /// wasi:sockets/instance: network() -> fd (0 = the single interface)
    SockNetwork,
    /// wasi:sockets/tcp-create-socket: create-tcp-socket(family, out-fd) -> errno
    SockTcpCreate,
    /// wasi:sockets/tcp: connect(fd, addr-ptr, addr-len, port) -> errno
    /// (addr = 4 raw IPv4 octets or a dotted quad; blocks until established)
    SockTcpConnect,
    /// listen(fd, port, backlog) -> errno
    SockTcpListen,
    /// accept(fd, out-fd) -> errno (blocks until a connection arrives)
    SockTcpAccept,
    /// known module, unknown function: ENOSYS
    Enosys,
}

/// The ops table: (module, import name) -> op.
static OPS: &[(&str, &str, WASI2Op)] = &[
    (module::EXIT, "exit", WASI2Op::Exit),
    (module::STDIO, "stdin", WASI2Op::Stdin),
    (module::STDIO, "stdout", WASI2Op::Stdout),
    (module::STDIO, "stderr", WASI2Op::Stderr),
    (module::ARGS, "args-sizes-get", WASI2Op::ArgsSizesGet),
    (module::ARGS, "args-get", WASI2Op::ArgsGet),
    (
        module::ENVIRON,
        "environ-sizes-get",
        WASI2Op::EnvironSizesGet,
    ),
    (module::ENVIRON, "environ-get", WASI2Op::EnvironGet),
    (module::WALL_CLOCK, "now", WASI2Op::WallNow),
    (module::WALL_CLOCK, "resolution", WASI2Op::WallResolution),
    (module::MONO_CLOCK, "now", WASI2Op::MonoNow),
    (module::MONO_CLOCK, "resolution", WASI2Op::MonoResolution),
    (module::RANDOM, "get-random-bytes", WASI2Op::GetRandomBytes),
    (module::RANDOM, "get-random-u64", WASI2Op::GetRandomU64),
    (module::FILESYSTEM, "fd-read", WASI2Op::FdRead),
    (module::FILESYSTEM, "fd-write", WASI2Op::FdWrite),
    (module::FILESYSTEM, "fd-close", WASI2Op::FdClose),
    (module::FILESYSTEM, "fd-seek", WASI2Op::FdSeek),
    (module::FILESYSTEM, "path-open", WASI2Op::PathOpen),
    (module::FILESYSTEM, "fd-readdir", WASI2Op::FdReaddir),
    (
        module::FILESYSTEM,
        "fd-filestat-get",
        WASI2Op::FdFilestatGet,
    ),
    (
        module::FILESYSTEM,
        "path-filestat-get",
        WASI2Op::PathFilestatGet,
    ),
    (
        module::FILESYSTEM,
        "fd-filestat-set-size",
        WASI2Op::FdFilestatSetSize,
    ),
    (
        module::FILESYSTEM,
        "path-create-directory",
        WASI2Op::PathCreateDirectory,
    ),
    (
        module::FILESYSTEM,
        "path-unlink-file",
        WASI2Op::PathUnlinkFile,
    ),
    (
        module::FILESYSTEM,
        "path-remove-directory",
        WASI2Op::PathRemoveDirectory,
    ),
    (module::FILESYSTEM, "path-rename", WASI2Op::PathRename),
    (module::POLL, "poll-oneoff", WASI2Op::PollOneoff),
    (module::SOCKETS_INSTANCE, "network", WASI2Op::SockNetwork),
    (
        module::SOCKETS_TCP_CREATE,
        "create-tcp-socket",
        WASI2Op::SockTcpCreate,
    ),
    (module::SOCKETS_TCP, "connect", WASI2Op::SockTcpConnect),
    (module::SOCKETS_TCP, "listen", WASI2Op::SockTcpListen),
    (module::SOCKETS_TCP, "accept", WASI2Op::SockTcpAccept),
];

/// Strip the `@version` suffix: `wasi:cli/args@0.2.0` -> `wasi:cli/args`.
fn norm_module(module: &str) -> &str {
    match module.split_once('@') {
        Some((base, _)) => base,
        None => module,
    }
}

/// True when `module` is one of the wasip2 interface module names (with or
/// without the `@0.2.x` suffix).
pub fn is_p2_module(module: &str) -> bool {
    let m = norm_module(module);
    MODULES.contains(&m)
}

/// (module, name) -> op; a known module with an unknown name is Enosys.
pub fn lookup(module: &str, name: &str) -> WASI2Op {
    let m = norm_module(module);
    OPS.iter()
        .find(|(mod_name, n, _)| *mod_name == m && *n == name)
        .map(|(_, _, op)| *op)
        .unwrap_or(WASI2Op::Enosys)
}

/// preview2 signature (params, results) of each op. Import declarations are
/// checked against this at link time (same as preview1).
pub fn signature(op: WASI2Op) -> (&'static [ValType], &'static [ValType]) {
    use ValType::*;
    match op {
        WASI2Op::Exit => (&[I32], &[]),
        WASI2Op::Stdin | WASI2Op::Stdout | WASI2Op::Stderr => (&[], &[I32]),
        WASI2Op::WallNow
        | WASI2Op::WallResolution
        | WASI2Op::MonoNow
        | WASI2Op::MonoResolution
        | WASI2Op::GetRandomU64 => (&[], &[I64]),
        WASI2Op::Enosys => (&[], &[I32]),
        WASI2Op::ArgsSizesGet
        | WASI2Op::ArgsGet
        | WASI2Op::EnvironSizesGet
        | WASI2Op::EnvironGet
        | WASI2Op::GetRandomBytes => (&[I32, I32], &[I32]),
        WASI2Op::FdClose => (&[I32], &[I32]),
        WASI2Op::FdRead | WASI2Op::FdWrite => (&[I32, I32, I32, I32], &[I32]),
        WASI2Op::FdSeek => (&[I32, I64, I32, I32], &[I32]),
        WASI2Op::PathOpen => (&[I32, I32, I32, I32, I32, I64, I64, I32, I32], &[I32]),
        WASI2Op::FdReaddir => (&[I32, I32, I32, I64, I32], &[I32]),
        WASI2Op::FdFilestatGet => (&[I32, I32], &[I32]),
        WASI2Op::FdFilestatSetSize => (&[I32, I64], &[I32]),
        WASI2Op::PathFilestatGet => (&[I32, I32, I32, I32, I32], &[I32]),
        WASI2Op::PathCreateDirectory | WASI2Op::PathUnlinkFile | WASI2Op::PathRemoveDirectory => {
            (&[I32, I32, I32], &[I32])
        }
        WASI2Op::PathRename => (&[I32, I32, I32, I32, I32, I32], &[I32]),
        WASI2Op::PollOneoff => (&[I32, I32, I32, I32], &[I32]),
        WASI2Op::SockNetwork => (&[], &[I32]),
        WASI2Op::SockTcpCreate | WASI2Op::SockTcpAccept => (&[I32, I32], &[I32]),
        WASI2Op::SockTcpConnect => (&[I32, I32, I32, I32], &[I32]),
        WASI2Op::SockTcpListen => (&[I32, I32, I32], &[I32]),
    }
}

/// One preview2 host call: pop args (signature order), push results;
/// `exit` unwinds with [`Error::Exit`]. The fd/string-table ops delegate to
/// the shared preview1 implementations in wasi.rs.
pub fn call(
    op: WASI2Op,
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
) -> Result<(), Error> {
    use crate::wasi::errno;
    use wasi::{pop_i32, pop_i64, push_i32};
    match op {
        WASI2Op::Exit => {
            let code = pop_i32(stack);
            return Err(Error::Exit(code as u32));
        }
        WASI2Op::Stdin => push_i32(stack, 0),
        WASI2Op::Stdout => push_i32(stack, 1),
        WASI2Op::Stderr => push_i32(stack, 2),
        WASI2Op::ArgsSizesGet => wasi::args_sizes_get(inst, stack, be),
        WASI2Op::ArgsGet => wasi::args_get(inst, stack, be),
        WASI2Op::EnvironSizesGet => wasi::environ_sizes_get(inst, stack, be),
        WASI2Op::EnvironGet => wasi::environ_get(inst, stack, be),
        WASI2Op::WallNow => stack.push(Val::I64(be.now_nanos(CLOCK_REALTIME) as i64)),
        WASI2Op::MonoNow => stack.push(Val::I64(be.now_nanos(CLOCK_MONOTONIC) as i64)),
        WASI2Op::WallResolution | WASI2Op::MonoResolution => {
            stack.push(Val::I64(CLOCK_RESOLUTION_NS as i64))
        }
        // same wire shape as preview1 random_get (ptr, len) -> errno
        WASI2Op::GetRandomBytes => wasi::random_get(inst, stack, be),
        WASI2Op::GetRandomU64 => {
            let mut buf = [0u8; 8];
            be.random(&mut buf);
            stack.push(Val::I64(i64::from_le_bytes(buf)));
        }
        WASI2Op::FdRead => wasi::fd_read(inst, stack, be),
        WASI2Op::FdWrite => wasi::fd_write(inst, stack, be),
        WASI2Op::FdClose => wasi::fd_close(stack, be),
        WASI2Op::FdSeek => wasi::fd_seek(inst, stack, be),
        WASI2Op::PathOpen => {
            let out_fd = pop_i32(stack) as u32;
            let fdflags = pop_i32(stack) as u32;
            let _rights_inheriting = pop_i64(stack);
            let rights_base = pop_i64(stack) as u64;
            let oflags = pop_i32(stack) as u32;
            let path_len = pop_i32(stack) as u32;
            let path_ptr = pop_i32(stack) as u32;
            let _dirflags = pop_i32(stack) as u32;
            let dir_fd = pop_i32(stack) as u32;
            let Some(path) = wasi::mem_slice(inst, path_ptr, path_len) else {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            };
            match be.path_open(dir_fd, &path, oflags, rights_base, fdflags) {
                Ok(fd) => {
                    if !wasi::wr_u32(inst, out_fd, fd) {
                        push_i32(stack, errno::FAULT as i32);
                        return Ok(());
                    }
                    push_i32(stack, errno::SUCCESS as i32);
                }
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::FdReaddir => {
            let buf_used = pop_i32(stack) as u32;
            let cookie = pop_i64(stack) as u64;
            let buf_len = pop_i32(stack) as u32;
            let buf = pop_i32(stack) as u32;
            let fd = pop_i32(stack) as u32;
            if !wasi::buf_in_bounds(inst, buf, buf_len) {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            }
            let mut used: u32 = 0;
            let mut ck = cookie;
            loop {
                match be.readdir(fd, ck) {
                    Err(e) => {
                        push_i32(stack, e as i32);
                        return Ok(());
                    }
                    Ok(None) => break,
                    Ok(Some((next, ftype, name))) => {
                        let need = DIRENT_SIZE.wrapping_add(name.len() as u32);
                        if buf_len.wrapping_sub(used) < need {
                            break; // does not fit: leave the cookie for the next call
                        }
                        let at = buf.wrapping_add(used);
                        // writes are in bounds: used + need <= buf_len was checked
                        let ok = wasi::wr_u64(inst, at, next)
                            && wasi::mem_write(inst, at.wrapping_add(DIRENT_TYPE_OFF), &[ftype])
                            && wasi::wr_u64(
                                inst,
                                at.wrapping_add(DIRENT_NAMLEN_OFF),
                                name.len() as u64,
                            )
                            && wasi::mem_write(inst, at.wrapping_add(DIRENT_SIZE), &name);
                        if !ok {
                            push_i32(stack, errno::FAULT as i32);
                            return Ok(());
                        }
                        used = used.wrapping_add(need);
                        ck = next;
                    }
                }
            }
            if !wasi::wr_u32(inst, buf_used, used) {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            }
            push_i32(stack, errno::SUCCESS as i32);
        }
        WASI2Op::FdFilestatGet => {
            let out = pop_i32(stack) as u32;
            let fd = pop_i32(stack) as u32;
            match be.fd_filestat_get(fd) {
                Ok(st) => {
                    if !wasi::mem_write(inst, out, &st.to_bytes()) {
                        push_i32(stack, errno::FAULT as i32);
                        return Ok(());
                    }
                    push_i32(stack, errno::SUCCESS as i32);
                }
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::FdFilestatSetSize => {
            let size = pop_i64(stack) as u64;
            let fd = pop_i32(stack) as u32;
            match be.fd_filestat_set_size(fd, size) {
                Ok(()) => push_i32(stack, errno::SUCCESS as i32),
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::PathFilestatGet => {
            let out = pop_i32(stack) as u32;
            let path_len = pop_i32(stack) as u32;
            let path_ptr = pop_i32(stack) as u32;
            let flags = pop_i32(stack) as u32;
            let dir_fd = pop_i32(stack) as u32;
            let Some(path) = wasi::mem_slice(inst, path_ptr, path_len) else {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            };
            match be.path_filestat_get(dir_fd, flags, &path) {
                Ok(st) => {
                    if !wasi::mem_write(inst, out, &st.to_bytes()) {
                        push_i32(stack, errno::FAULT as i32);
                        return Ok(());
                    }
                    push_i32(stack, errno::SUCCESS as i32);
                }
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::PathCreateDirectory => path_op(inst, stack, be, PathOp::CreateDirectory),
        WASI2Op::PathUnlinkFile => path_op(inst, stack, be, PathOp::UnlinkFile),
        WASI2Op::PathRemoveDirectory => path_op(inst, stack, be, PathOp::RemoveDirectory),
        WASI2Op::PathRename => {
            let new_len = pop_i32(stack) as u32;
            let new_ptr = pop_i32(stack) as u32;
            let new_dir_fd = pop_i32(stack) as u32;
            let old_len = pop_i32(stack) as u32;
            let old_ptr = pop_i32(stack) as u32;
            let old_dir_fd = pop_i32(stack) as u32;
            let (Some(old), Some(new)) = (
                wasi::mem_slice(inst, old_ptr, old_len),
                wasi::mem_slice(inst, new_ptr, new_len),
            ) else {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            };
            match be.path_rename(old_dir_fd, &old, new_dir_fd, &new) {
                Ok(()) => push_i32(stack, errno::SUCCESS as i32),
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::PollOneoff => {
            use wasi::poll;
            let nevents_ptr = pop_i32(stack) as u32;
            let nsubs = pop_i32(stack) as u32;
            let out = pop_i32(stack) as u32;
            let in_ptr = pop_i32(stack) as u32;
            if nsubs == 0 || nsubs > poll::MAX_SUBS {
                push_i32(stack, errno::INVAL as i32);
                return Ok(());
            }
            let subs_len = nsubs as usize * poll::SUB_SIZE;
            let events_cap = nsubs as usize * poll::EVENT_SIZE;
            if !wasi::buf_in_bounds(inst, in_ptr, subs_len as u32)
                || !wasi::buf_in_bounds(inst, out, events_cap as u32)
            {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            }
            let Some(subs) = wasi::mem_slice(inst, in_ptr, subs_len as u32) else {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            };
            match be.poll_oneoff(&subs) {
                Ok(events) => {
                    let nev = events.len() / poll::EVENT_SIZE;
                    if events.len() % poll::EVENT_SIZE != 0
                        || nev > nsubs as usize
                        || !wasi::mem_write(inst, out, &events)
                        || !wasi::wr_u32(inst, nevents_ptr, nev as u32)
                    {
                        push_i32(stack, errno::FAULT as i32);
                        return Ok(());
                    }
                    push_i32(stack, errno::SUCCESS as i32);
                }
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::SockNetwork => push_i32(stack, 0), // one interface: network fd 0
        WASI2Op::SockTcpCreate => {
            let out_fd = pop_i32(stack) as u32;
            let family = pop_i32(stack) as u32;
            match be.sock_tcp_create(family) {
                Ok(fd) => {
                    if !wasi::wr_u32(inst, out_fd, fd) {
                        push_i32(stack, errno::FAULT as i32);
                        return Ok(());
                    }
                    push_i32(stack, errno::SUCCESS as i32);
                }
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::SockTcpConnect => {
            let port = pop_i32(stack) as u32;
            let addr_len = pop_i32(stack) as u32;
            let addr_ptr = pop_i32(stack) as u32;
            let fd = pop_i32(stack) as u32;
            let Some(addr) = wasi::mem_slice(inst, addr_ptr, addr_len) else {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            };
            match be.sock_tcp_connect(fd, &addr, port as u16) {
                Ok(()) => push_i32(stack, errno::SUCCESS as i32),
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::SockTcpListen => {
            let backlog = pop_i32(stack) as u32;
            let port = pop_i32(stack) as u32;
            let fd = pop_i32(stack) as u32;
            match be.sock_tcp_listen(fd, port as u16, backlog) {
                Ok(()) => push_i32(stack, errno::SUCCESS as i32),
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::SockTcpAccept => {
            let out_fd = pop_i32(stack) as u32;
            let fd = pop_i32(stack) as u32;
            match be.sock_tcp_accept(fd) {
                Ok(new_fd) => {
                    if !wasi::wr_u32(inst, out_fd, new_fd) {
                        push_i32(stack, errno::FAULT as i32);
                        return Ok(());
                    }
                    push_i32(stack, errno::SUCCESS as i32);
                }
                Err(e) => push_i32(stack, e as i32),
            }
        }
        WASI2Op::Enosys => push_i32(stack, errno::NOSYS as i32),
    }
    Ok(())
}

/// Which path-leaf op a `path-*` call performs (the three share the wire
/// shape `(dirfd, path-ptr, path-len) -> errno`).
enum PathOp {
    CreateDirectory,
    UnlinkFile,
    RemoveDirectory,
}

/// Shared body of path-create-directory / path-unlink-file /
/// path-remove-directory.
fn path_op(
    inst: &Instance,
    stack: &mut crate::interp::Stack,
    be: &mut dyn WASIBackend,
    op: PathOp,
) {
    use crate::wasi::errno;
    use wasi::{pop_i32, push_i32};
    let path_len = pop_i32(stack) as u32;
    let path_ptr = pop_i32(stack) as u32;
    let dir_fd = pop_i32(stack) as u32;
    let Some(path) = wasi::mem_slice(inst, path_ptr, path_len) else {
        push_i32(stack, errno::FAULT as i32);
        return;
    };
    let r = match op {
        PathOp::CreateDirectory => be.path_create_directory(dir_fd, &path),
        PathOp::UnlinkFile => be.path_unlink_file(dir_fd, &path),
        PathOp::RemoveDirectory => be.path_remove_directory(dir_fd, &path),
    };
    match r {
        Ok(()) => push_i32(stack, errno::SUCCESS as i32),
        Err(e) => push_i32(stack, e as i32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interp::{Stack, Store};
    use crate::wasi::errno;
    use alloc::rc::Rc;
    use alloc::vec;
    use alloc::vec::Vec;

    /// `(module (memory 1))` — enough to back the guest-memory helpers.
    const MEM_MODULE: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + version
        0x05, 0x03, 0x01, 0x00, 0x01, // memory section: 1 memory, min 1 page
    ];

    /// (filetype, name) of one mock directory entry.
    type MockDirEnt = (u8, &'static [u8]);

    struct Mock {
        written: Vec<u8>,
        files: Vec<(u32, Vec<u8>)>, // fd -> content
        next_fd: u32,
        // fd -> Some(entries) for dir fds, None for open non-dir fds
        dirs: Vec<(u32, Option<Vec<MockDirEnt>>)>,
        made_dirs: Vec<Vec<u8>>,
        unlinked: Vec<Vec<u8>>,
        removed: Vec<Vec<u8>>,
        renamed: Vec<(Vec<u8>, Vec<u8>)>,
        socks_created: Vec<u32>,
        socks_connected: Vec<(u32, Vec<u8>, u16)>,
        socks_listened: Vec<(u32, u16, u32)>,
        next_sock_fd: u32,
    }

    impl Mock {
        fn new() -> Mock {
            Mock {
                written: Vec::new(),
                files: vec![(4, b"file-data".to_vec())],
                next_fd: 5,
                dirs: vec![(3, Some(vec![(7, b"a.txt"), (3, b"sub")])), (4, None)],
                made_dirs: Vec::new(),
                unlinked: Vec::new(),
                removed: Vec::new(),
                renamed: Vec::new(),
                socks_created: Vec::new(),
                socks_connected: Vec::new(),
                socks_listened: Vec::new(),
                next_sock_fd: 10,
            }
        }
    }

    impl WASIBackend for Mock {
        fn write(&mut self, fd: u32, buf: &[u8]) -> u32 {
            if fd == 1 || fd == 2 {
                self.written.extend_from_slice(buf);
                return errno::SUCCESS;
            }
            match self.files.iter_mut().find(|(f, _)| *f == fd) {
                Some((_, data)) => {
                    data.extend_from_slice(buf);
                    errno::SUCCESS
                }
                None => errno::BADF,
            }
        }
        fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<u32, u32> {
            match self.files.iter().find(|(f, _)| *f == fd) {
                Some((_, data)) => {
                    let n = data.len().min(buf.len());
                    buf[..n].copy_from_slice(&data[..n]);
                    Ok(n as u32)
                }
                None => Err(errno::BADF),
            }
        }
        fn close(&mut self, fd: u32) -> u32 {
            if self.files.iter().any(|(f, _)| *f == fd) {
                self.files.retain(|(f, _)| *f != fd);
                errno::SUCCESS
            } else {
                errno::BADF
            }
        }
        fn seek(&mut self, _fd: u32, _off: i64, _whence: u8, new: &mut u64) -> u32 {
            *new = 7;
            errno::SUCCESS
        }
        fn now_nanos(&mut self, clock_id: u32) -> u64 {
            1000 + clock_id as u64
        }
        fn random(&mut self, buf: &mut [u8]) {
            buf.fill(0xCD);
        }
        fn args(&self) -> Vec<Vec<u8>> {
            vec![b"prog".to_vec(), b"a1".to_vec()]
        }
        fn environ(&self) -> Vec<Vec<u8>> {
            vec![b"K=V".to_vec()]
        }
        fn path_open(
            &mut self,
            dir_fd: u32,
            path: &[u8],
            _oflags: u32,
            _rights_base: u64,
            _fdflags: u32,
        ) -> Result<u32, u32> {
            if dir_fd != PREOPEN_FD {
                return Err(errno::BADF);
            }
            if path == b"missing" {
                return Err(errno::NOENT);
            }
            let fd = self.next_fd;
            self.next_fd += 1;
            self.files.push((fd, Vec::new()));
            Ok(fd)
        }
        fn readdir(&mut self, fd: u32, cookie: u64) -> Result<Option<(u64, u8, Vec<u8>)>, u32> {
            let Some((_, entries)) = self.dirs.iter().find(|(f, _)| *f == fd) else {
                return Err(errno::BADF);
            };
            let Some(entries) = entries else {
                return Err(errno::NOTDIR);
            };
            Ok(entries
                .get(cookie as usize)
                .map(|(ft, name)| (cookie + 1, *ft, name.to_vec())))
        }
        fn fd_filestat_set_size(&mut self, fd: u32, size: u64) -> Result<(), u32> {
            if fd == PREOPEN_FD {
                return Err(errno::ISDIR);
            }
            match self.files.iter_mut().find(|(f, _)| *f == fd) {
                Some((_, data)) => {
                    data.resize(size as usize, 0);
                    Ok(())
                }
                None => Err(errno::BADF),
            }
        }
        fn fd_filestat_get(&mut self, fd: u32) -> Result<wasi::Filestat, u32> {
            if fd == PREOPEN_FD {
                return Ok(wasi::Filestat {
                    filetype: wasi::filetype::DIRECTORY,
                    size: 2,
                    ..Default::default()
                });
            }
            self.files
                .iter()
                .find(|(f, _)| *f == fd)
                .map(|(_, data)| wasi::Filestat {
                    filetype: wasi::filetype::REGULAR_FILE,
                    size: data.len() as u64,
                    nlink: 1,
                    ..Default::default()
                })
                .ok_or(errno::BADF)
        }
        fn path_filestat_get(
            &mut self,
            dir_fd: u32,
            _flags: u32,
            path: &[u8],
        ) -> Result<wasi::Filestat, u32> {
            if dir_fd != PREOPEN_FD {
                return Err(errno::BADF);
            }
            if path == b"missing" {
                return Err(errno::NOENT);
            }
            Ok(wasi::Filestat {
                filetype: wasi::filetype::REGULAR_FILE,
                size: 9,
                nlink: 1,
                ..Default::default()
            })
        }
        fn path_create_directory(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
            if dir_fd != PREOPEN_FD {
                return Err(errno::BADF);
            }
            self.made_dirs.push(path.to_vec());
            Ok(())
        }
        fn path_unlink_file(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
            if dir_fd != PREOPEN_FD {
                return Err(errno::BADF);
            }
            if path == b"sub" {
                return Err(errno::ISDIR);
            }
            self.unlinked.push(path.to_vec());
            Ok(())
        }
        fn path_remove_directory(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
            if dir_fd != PREOPEN_FD {
                return Err(errno::BADF);
            }
            self.removed.push(path.to_vec());
            Ok(())
        }
        fn path_rename(
            &mut self,
            old_dir_fd: u32,
            old_path: &[u8],
            new_dir_fd: u32,
            new_path: &[u8],
        ) -> Result<(), u32> {
            if old_dir_fd != PREOPEN_FD || new_dir_fd != PREOPEN_FD {
                return Err(errno::BADF);
            }
            self.renamed.push((old_path.to_vec(), new_path.to_vec()));
            Ok(())
        }
        fn sock_tcp_create(&mut self, family: u32) -> Result<u32, u32> {
            if family > 1 {
                return Err(errno::INVAL); // only unspecified/ipv4 exist here
            }
            self.socks_created.push(family);
            let fd = self.next_sock_fd;
            self.next_sock_fd += 1;
            Ok(fd)
        }
        fn sock_tcp_connect(&mut self, fd: u32, addr: &[u8], port: u16) -> Result<(), u32> {
            if fd != 10 {
                return Err(errno::BADF);
            }
            self.socks_connected.push((fd, addr.to_vec(), port));
            Ok(())
        }
        fn sock_tcp_listen(&mut self, fd: u32, port: u16, backlog: u32) -> Result<(), u32> {
            if fd != 10 {
                return Err(errno::BADF);
            }
            self.socks_listened.push((fd, port, backlog));
            Ok(())
        }
        fn sock_tcp_accept(&mut self, fd: u32) -> Result<u32, u32> {
            if fd != 10 {
                return Err(errno::BADF);
            }
            let fd = self.next_sock_fd;
            self.next_sock_fd += 1;
            Ok(fd)
        }
        fn poll_oneoff(&mut self, subs: &[u8]) -> Result<Vec<u8>, u32> {
            use crate::wasi::poll;
            use crate::wasi::{poll_rd_u32, poll_rd_u64, poll_wr_u16, poll_wr_u64};
            let mut events = Vec::new();
            for i in 0..subs.len() / poll::SUB_SIZE {
                let s = &subs[i * poll::SUB_SIZE..(i + 1) * poll::SUB_SIZE];
                let userdata = poll_rd_u64(s, poll::SUB_USERDATA);
                match s[poll::SUB_KIND] {
                    poll::KIND_CLOCK => {} // never ready in the mock
                    poll::KIND_FD_READ | poll::KIND_FD_WRITE => {
                        let fd = poll_rd_u32(s, poll::SUB_FD);
                        let ready =
                            (s[poll::SUB_KIND] == poll::KIND_FD_WRITE && fd == 1) || fd == 4;
                        let mut ev = vec![0u8; poll::EVENT_SIZE];
                        poll_wr_u64(&mut ev, poll::EVENT_USERDATA, userdata);
                        ev[poll::EVENT_KIND] = s[poll::SUB_KIND];
                        if fd == 99 {
                            poll_wr_u16(&mut ev, poll::EVENT_ERROR, errno::BADF as u16);
                        } else if ready {
                            poll_wr_u64(&mut ev, poll::EVENT_NBYTES, 1);
                        } else {
                            continue;
                        }
                        events.extend_from_slice(&ev);
                    }
                    _ => return Err(errno::INVAL),
                }
            }
            if events.is_empty() {
                return Err(errno::INVAL);
            }
            Ok(events)
        }
    }

    fn mem_instance() -> Rc<Instance> {
        let mut store = Store::new();
        store.load_module("m", MEM_MODULE).unwrap();
        store.get_instance("m").unwrap().clone()
    }

    fn run(
        op: WASI2Op,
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

    #[test]
    fn fd_filestat_set_size_resizes_and_names_the_condition() {
        let mut be = Mock::new();
        let inst = mem_instance();
        let size = |n: u64| Val::I64(n as i64);
        // fd 4 holds "file-data" (9 bytes): shrink, then grow
        let (res, _) = run(
            WASI2Op::FdFilestatSetSize,
            &inst,
            &[i32v(4), size(3)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::SUCCESS as i32)]);
        assert_eq!(be.files[0].1, b"fil".to_vec());
        let (res, _) = run(
            WASI2Op::FdFilestatSetSize,
            &inst,
            &[i32v(4), size(5)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::SUCCESS as i32)]);
        assert_eq!(be.files[0].1, b"fil\0\0".to_vec());
        // the preopen is a directory: EISDIR, not EBADF
        let (res, _) = run(
            WASI2Op::FdFilestatSetSize,
            &inst,
            &[i32v(PREOPEN_FD as i32), size(0)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::ISDIR as i32)]);
        // an fd that was never opened is the one case that IS EBADF
        let (res, _) = run(
            WASI2Op::FdFilestatSetSize,
            &inst,
            &[i32v(99), size(0)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::BADF as i32)]);
        // a backend without a truncate op (the trait default) says ENOSYS
        struct NoTruncate;
        impl WASIBackend for NoTruncate {
            fn write(&mut self, _fd: u32, _buf: &[u8]) -> u32 {
                errno::SUCCESS
            }
            fn read(&mut self, _fd: u32, _buf: &mut [u8]) -> Result<u32, u32> {
                Ok(0)
            }
            fn close(&mut self, _fd: u32) -> u32 {
                errno::SUCCESS
            }
            fn seek(&mut self, _fd: u32, _off: i64, _whence: u8, new: &mut u64) -> u32 {
                *new = 0;
                errno::SUCCESS
            }
            fn now_nanos(&mut self, _clock_id: u32) -> u64 {
                0
            }
            fn random(&mut self, _buf: &mut [u8]) {}
            fn args(&self) -> Vec<Vec<u8>> {
                Vec::new()
            }
            fn environ(&self) -> Vec<Vec<u8>> {
                Vec::new()
            }
        }
        let mut plain = NoTruncate;
        let mut st = Stack::new();
        st.push(i32v(4));
        st.push(size(0));
        call(WASI2Op::FdFilestatSetSize, &inst, &mut st, &mut plain).unwrap();
        assert_eq!(st.pop(), Some(i32v(errno::NOSYS as i32)));
    }

    #[test]
    fn module_names_versioned_or_not() {
        assert!(is_p2_module("wasi:cli/stdio@0.2.0"));
        assert!(is_p2_module("wasi:cli/stdio"));
        assert!(is_p2_module("wasi:filesystem/filesystem@0.2.0"));
        assert!(!is_p2_module("wasi_snapshot_preview1"));
        assert!(!is_p2_module("wasi:cli/unknown@0.2.0"));
        assert!(!is_p2_module("moos"));
        assert_eq!(lookup("wasi:cli/stdio@0.2.0", "stdout"), WASI2Op::Stdout);
        assert_eq!(lookup("wasi:cli/stdio", "nope"), WASI2Op::Enosys);
        assert_eq!(
            lookup("wasi:filesystem/filesystem@0.2.3", "path-open"),
            WASI2Op::PathOpen
        );
        assert_eq!(
            lookup("wasi:io/poll@0.2.0", "poll-oneoff"),
            WASI2Op::PollOneoff
        );
        assert!(is_p2_module("wasi:io/poll"));
    }

    #[test]
    fn stdio_getters_and_clocks_and_random() {
        let inst = mem_instance();
        let mut be = Mock::new();
        let (res, _) = run(WASI2Op::Stdin, &inst, &[], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        let (res, _) = run(WASI2Op::Stdout, &inst, &[], &mut be);
        assert_eq!(res, vec![i32v(1)]);
        let (res, _) = run(WASI2Op::Stderr, &inst, &[], &mut be);
        assert_eq!(res, vec![i32v(2)]);
        // wall now = clock id 0 + 1000, mono = id 1 + 1000
        let (res, _) = run(WASI2Op::WallNow, &inst, &[], &mut be);
        assert_eq!(res, vec![Val::I64(1000)]);
        let (res, _) = run(WASI2Op::MonoNow, &inst, &[], &mut be);
        assert_eq!(res, vec![Val::I64(1001)]);
        let (res, _) = run(WASI2Op::MonoResolution, &inst, &[], &mut be);
        assert_eq!(res, vec![Val::I64(CLOCK_RESOLUTION_NS as i64)]);
        // get-random-bytes fills the buffer, get-random-u64 returns 0xCD..
        let (res, _) = run(
            WASI2Op::GetRandomBytes,
            &inst,
            &[i32v(64), i32v(8)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::mem_slice(&inst, 64, 8).unwrap(), vec![0xCD; 8]);
        let (res, _) = run(
            WASI2Op::GetRandomBytes,
            &inst,
            &[i32v(65530), i32v(8)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::FAULT as i32)]);
        let (res, _) = run(WASI2Op::GetRandomU64, &inst, &[], &mut be);
        assert_eq!(res, vec![Val::I64(0xCDCDCDCDCDCDCDCDu64 as i64)]);
    }

    #[test]
    fn args_environ_delegate_to_shared_impl() {
        let inst = mem_instance();
        let mut be = Mock::new();
        let (res, _) = run(WASI2Op::ArgsSizesGet, &inst, &[i32v(48), i32v(52)], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::rd_u32(&inst, 48), Some(2));
        assert_eq!(wasi::rd_u32(&inst, 52), Some(4 + 1 + 2 + 1));
        let (res, _) = run(WASI2Op::EnvironGet, &inst, &[i32v(56), i32v(64)], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::mem_slice(&inst, 64, 4).unwrap(), b"K=V\0");
    }

    #[test]
    fn fd_ops_delegate_to_shared_impl() {
        let inst = mem_instance();
        let mut be = Mock::new();
        // fd-write to stdout: iovec {base=64, len=3} at 0, "hey" at 64
        wasi::wr_u32(&inst, 0, 64);
        wasi::wr_u32(&inst, 4, 3);
        assert!(wasi::mem_write(&inst, 64, b"hey"));
        let (res, _) = run(
            WASI2Op::FdWrite,
            &inst,
            &[i32v(1), i32v(0), i32v(1), i32v(16)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(be.written, b"hey");
        assert_eq!(wasi::rd_u32(&inst, 16), Some(3));
        // fd-read on a bad fd -> EBADF
        let (res, _) = run(
            WASI2Op::FdRead,
            &inst,
            &[i32v(99), i32v(0), i32v(1), i32v(16)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::BADF as i32)]);
        // fd-seek stores the new offset (mock returns 7)
        let (res, _) = run(
            WASI2Op::FdSeek,
            &inst,
            &[i32v(4), Val::I64(2), i32v(0), i32v(24)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::rd_u32(&inst, 24), Some(7));
        // fd-close on the mock's file fd 4
        let (res, _) = run(WASI2Op::FdClose, &inst, &[i32v(4)], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        let (res, _) = run(WASI2Op::FdClose, &inst, &[i32v(4)], &mut be);
        assert_eq!(res, vec![i32v(errno::BADF as i32)]);
    }

    #[test]
    fn path_open_writes_out_fd() {
        let inst = mem_instance();
        let mut be = Mock::new();
        // path "data.txt" at 64 (8 bytes)
        assert!(wasi::mem_write(&inst, 64, b"data.txt"));
        // path-open(dirfd=3, dirflags=0, path=64, len=8, oflags=0,
        //           rights=FD_READ, rights-inh=0, fdflags=0, out=32)
        let (res, _) = run(
            WASI2Op::PathOpen,
            &inst,
            &[
                i32v(3),
                i32v(0),
                i32v(64),
                i32v(8),
                i32v(0),
                Val::I64(rights::FD_READ as i64),
                Val::I64(0),
                i32v(0),
                i32v(32),
            ],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::rd_u32(&inst, 32), Some(5)); // mock's next fd
                                                      // missing file -> ENOENT, out untouched
        assert!(wasi::mem_write(&inst, 64, b"missing"));
        let (res, _) = run(
            WASI2Op::PathOpen,
            &inst,
            &[
                i32v(3),
                i32v(0),
                i32v(64),
                i32v(7),
                i32v(0),
                Val::I64(rights::FD_READ as i64),
                Val::I64(0),
                i32v(0),
                i32v(32),
            ],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::NOENT as i32)]);
        // bad dir fd -> EBADF; OOB path pointer -> EFAULT
        let (res, _) = run(
            WASI2Op::PathOpen,
            &inst,
            &[
                i32v(9),
                i32v(0),
                i32v(64),
                i32v(8),
                i32v(0),
                Val::I64(0),
                Val::I64(0),
                i32v(0),
                i32v(32),
            ],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::BADF as i32)]);
        let (res, _) = run(
            WASI2Op::PathOpen,
            &inst,
            &[
                i32v(3),
                i32v(0),
                i32v(65530),
                i32v(8),
                i32v(0),
                Val::I64(0),
                Val::I64(0),
                i32v(0),
                i32v(32),
            ],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::FAULT as i32)]);
    }

    #[test]
    fn fs_ops_readdir_filestat_path_ops() {
        let inst = mem_instance();
        let mut be = Mock::new();
        // fd-readdir(fd=3, buf=1024, buf_len=128, cookie=0, buf_used=900)
        let (res, _) = run(
            WASI2Op::FdReaddir,
            &inst,
            &[i32v(3), i32v(1024), i32v(128), Val::I64(0), i32v(900)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::rd_u32(&inst, 900), Some(56)); // 29 + 24 + 3
                                                        // entry 0 at 1024: d_next=1, d_type=7, d_namlen=5, "a.txt"
        assert_eq!(wasi::mem_slice(&inst, 1024, 8).unwrap(), 1u64.to_le_bytes());
        assert_eq!(wasi::mem_slice(&inst, 1032, 1).unwrap(), vec![7]);
        assert_eq!(wasi::mem_slice(&inst, 1040, 8).unwrap(), 5u64.to_le_bytes());
        assert_eq!(wasi::mem_slice(&inst, 1048, 5).unwrap(), b"a.txt");
        // entry 1 at 1053 (1024 + 24 + 5): d_next=2, d_type=3 (dir), d_namlen=3, "sub"
        assert_eq!(wasi::mem_slice(&inst, 1053, 8).unwrap(), 2u64.to_le_bytes());
        assert_eq!(wasi::mem_slice(&inst, 1061, 1).unwrap(), vec![3]);
        assert_eq!(wasi::mem_slice(&inst, 1069, 8).unwrap(), 3u64.to_le_bytes());
        assert_eq!(wasi::mem_slice(&inst, 1077, 3).unwrap(), b"sub");
        // continue from cookie 2 -> end, used = 0
        let (res, _) = run(
            WASI2Op::FdReaddir,
            &inst,
            &[i32v(3), i32v(1024), i32v(128), Val::I64(2), i32v(900)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::rd_u32(&inst, 900), Some(0));
        // non-dir fd -> ENOTDIR, bad fd -> EBADF, OOB buf -> EFAULT
        let (res, _) = run(
            WASI2Op::FdReaddir,
            &inst,
            &[i32v(4), i32v(1024), i32v(128), Val::I64(0), i32v(900)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::NOTDIR as i32)]);
        let (res, _) = run(
            WASI2Op::FdReaddir,
            &inst,
            &[i32v(99), i32v(1024), i32v(128), Val::I64(0), i32v(900)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::BADF as i32)]);
        let (res, _) = run(
            WASI2Op::FdReaddir,
            &inst,
            &[i32v(3), i32v(65530), i32v(128), Val::I64(0), i32v(900)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::FAULT as i32)]);
        // fd-filestat-get on the preopen (dir, size 2) and on file fd 4
        let (res, _) = run(
            WASI2Op::FdFilestatGet,
            &inst,
            &[i32v(3), i32v(700)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::mem_slice(&inst, 700 + 16, 1).unwrap(), vec![3]);
        assert_eq!(
            wasi::mem_slice(&inst, 700 + 32, 8).unwrap(),
            2u64.to_le_bytes()
        );
        let (res, _) = run(
            WASI2Op::FdFilestatGet,
            &inst,
            &[i32v(4), i32v(700)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::mem_slice(&inst, 700 + 16, 1).unwrap(), vec![7]);
        assert_eq!(
            wasi::mem_slice(&inst, 700 + 32, 8).unwrap(),
            9u64.to_le_bytes()
        );
        let (res, _) = run(
            WASI2Op::FdFilestatGet,
            &inst,
            &[i32v(99), i32v(700)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::BADF as i32)]);
        // path-filestat-get: "missing" at 64 -> ENOENT, "x" -> size 9
        assert!(wasi::mem_write(&inst, 64, b"missing"));
        let (res, _) = run(
            WASI2Op::PathFilestatGet,
            &inst,
            &[i32v(3), i32v(0), i32v(64), i32v(7), i32v(700)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::NOENT as i32)]);
        assert!(wasi::mem_write(&inst, 64, b"x"));
        let (res, _) = run(
            WASI2Op::PathFilestatGet,
            &inst,
            &[i32v(3), i32v(0), i32v(64), i32v(1), i32v(700)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(
            wasi::mem_slice(&inst, 700 + 32, 8).unwrap(),
            9u64.to_le_bytes()
        );
        // path-create-directory / unlink / remove-directory / rename
        assert!(wasi::mem_write(&inst, 64, b"newdir"));
        let (res, _) = run(
            WASI2Op::PathCreateDirectory,
            &inst,
            &[i32v(3), i32v(64), i32v(6)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(be.made_dirs, vec![b"newdir".to_vec()]);
        assert!(wasi::mem_write(&inst, 64, b"sub"));
        let (res, _) = run(
            WASI2Op::PathUnlinkFile,
            &inst,
            &[i32v(3), i32v(64), i32v(3)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::ISDIR as i32)]);
        assert!(wasi::mem_write(&inst, 64, b"gone.txt"));
        let (res, _) = run(
            WASI2Op::PathUnlinkFile,
            &inst,
            &[i32v(3), i32v(64), i32v(8)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(be.unlinked, vec![b"gone.txt".to_vec()]);
        let (res, _) = run(
            WASI2Op::PathRemoveDirectory,
            &inst,
            &[i32v(3), i32v(64), i32v(8)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(be.removed, vec![b"gone.txt".to_vec()]);
        // rename: "a.txt" at 64 (5), "b.txt" at 80 (5)
        assert!(wasi::mem_write(&inst, 64, b"a.txt"));
        assert!(wasi::mem_write(&inst, 80, b"b.txt"));
        let (res, _) = run(
            WASI2Op::PathRename,
            &inst,
            &[i32v(3), i32v(64), i32v(5), i32v(3), i32v(80), i32v(5)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(be.renamed, vec![(b"a.txt".to_vec(), b"b.txt".to_vec())]);
        // bad dir fd on a path op -> EBADF
        let (res, _) = run(
            WASI2Op::PathCreateDirectory,
            &inst,
            &[i32v(9), i32v(64), i32v(5)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::BADF as i32)]);
    }

    #[test]
    fn poll_oneoff_subs_in_events_out() {
        use crate::wasi::poll;
        use crate::wasi::{poll_rd_u16, poll_rd_u64, poll_wr_u32, poll_wr_u64};
        let inst = mem_instance();
        let mut be = Mock::new();
        // subs at 1024 (3 x 48): fd_write fd=1 ud=0xAAAA, clock mono ud=0xBBBB,
        // fd_read fd=99 ud=0xCCCC
        let mut subs = vec![0u8; 3 * poll::SUB_SIZE];
        poll_wr_u64(&mut subs, poll::SUB_USERDATA, 0xAAAA);
        subs[poll::SUB_KIND] = poll::KIND_FD_WRITE;
        poll_wr_u32(&mut subs, poll::SUB_FD, 1);
        let s1 = poll::SUB_SIZE;
        poll_wr_u64(&mut subs[s1..], poll::SUB_USERDATA, 0xBBBB);
        subs[s1 + poll::SUB_KIND] = poll::KIND_CLOCK;
        poll_wr_u32(
            &mut subs[s1..],
            poll::SUB_CLOCK_ID,
            crate::wasi2::CLOCK_MONOTONIC,
        );
        poll_wr_u64(&mut subs[s1..], poll::SUB_TIMEOUT, 1_000_000);
        let s2 = 2 * poll::SUB_SIZE;
        poll_wr_u64(&mut subs[s2..], poll::SUB_USERDATA, 0xCCCC);
        subs[s2 + poll::SUB_KIND] = poll::KIND_FD_READ;
        poll_wr_u32(&mut subs[s2..], poll::SUB_FD, 99);
        assert!(wasi::mem_write(&inst, 1024, &subs));
        // poll-oneoff(in=1024, out=2048, nsubs=3, nevents=3000)
        let (res, _) = run(
            WASI2Op::PollOneoff,
            &inst,
            &[i32v(1024), i32v(2048), i32v(3), i32v(3000)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::rd_u32(&inst, 3000), Some(2)); // clock not ready
                                                        // event 0 at 2048: ud 0xAAAA, error 0, kind fd_write, nbytes 1
        let e0 = wasi::mem_slice(&inst, 2048, poll::EVENT_SIZE as u32).unwrap();
        assert_eq!(poll_rd_u64(&e0, poll::EVENT_USERDATA), 0xAAAA);
        assert_eq!(poll_rd_u16(&e0, poll::EVENT_ERROR), 0);
        assert_eq!(e0[poll::EVENT_KIND], poll::KIND_FD_WRITE);
        assert_eq!(poll_rd_u64(&e0, poll::EVENT_NBYTES), 1);
        // event 1 at 2080: ud 0xCCCC, error EBADF, kind fd_read
        let e1 = wasi::mem_slice(
            &inst,
            2048 + poll::EVENT_SIZE as u32,
            poll::EVENT_SIZE as u32,
        )
        .unwrap();
        assert_eq!(poll_rd_u64(&e1, poll::EVENT_USERDATA), 0xCCCC);
        assert_eq!(poll_rd_u16(&e1, poll::EVENT_ERROR), errno::BADF as u16);
        assert_eq!(e1[poll::EVENT_KIND], poll::KIND_FD_READ);
        // nsubs 0 / over the cap -> EINVAL; OOB in pointer -> EFAULT
        let (res, _) = run(
            WASI2Op::PollOneoff,
            &inst,
            &[i32v(1024), i32v(2048), i32v(0), i32v(3000)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::INVAL as i32)]);
        let (res, _) = run(
            WASI2Op::PollOneoff,
            &inst,
            &[
                i32v(1024),
                i32v(2048),
                i32v(poll::MAX_SUBS as i32 + 1),
                i32v(3000),
            ],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::INVAL as i32)]);
        let (res, _) = run(
            WASI2Op::PollOneoff,
            &inst,
            &[i32v(65530), i32v(2048), i32v(3), i32v(3000)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::FAULT as i32)]);
    }

    #[test]
    fn socket_ops_dispatch_to_backend() {
        let inst = mem_instance();
        let mut be = Mock::new();
        // network() -> fd 0 (the single interface)
        let (res, _) = run(WASI2Op::SockNetwork, &inst, &[], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        // create-tcp-socket(family=1, out=32) -> SUCCESS, fd 10 written to out
        let (res, _) = run(WASI2Op::SockTcpCreate, &inst, &[i32v(1), i32v(32)], &mut be);
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::rd_u32(&inst, 32), Some(10));
        assert_eq!(be.socks_created, vec![1]);
        // family 2 (ipv6) -> EINVAL, no fd written
        let (res, _) = run(WASI2Op::SockTcpCreate, &inst, &[i32v(2), i32v(36)], &mut be);
        assert_eq!(res, vec![i32v(errno::INVAL as i32)]);
        assert_eq!(wasi::rd_u32(&inst, 36), Some(0));
        // connect(fd=10, addr at 64 (4 raw octets), len 4, port 18084)
        assert!(wasi::mem_write(&inst, 64, &[10, 0, 2, 2]));
        let (res, _) = run(
            WASI2Op::SockTcpConnect,
            &inst,
            &[i32v(10), i32v(64), i32v(4), i32v(18084)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(be.socks_connected, vec![(10, vec![10, 0, 2, 2], 18084)]);
        // OOB addr pointer -> EFAULT, backend not called
        let (res, _) = run(
            WASI2Op::SockTcpConnect,
            &inst,
            &[i32v(10), i32v(65534), i32v(4), i32v(18084)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(errno::FAULT as i32)]);
        assert_eq!(be.socks_connected.len(), 1);
        // listen(fd=10, port=2223, backlog=1)
        let (res, _) = run(
            WASI2Op::SockTcpListen,
            &inst,
            &[i32v(10), i32v(2223), i32v(1)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(be.socks_listened, vec![(10, 2223, 1)]);
        // accept(fd=10, out=32) -> SUCCESS, fd 11 written to out
        let (res, _) = run(
            WASI2Op::SockTcpAccept,
            &inst,
            &[i32v(10), i32v(32)],
            &mut be,
        );
        assert_eq!(res, vec![i32v(0)]);
        assert_eq!(wasi::rd_u32(&inst, 32), Some(11));
        // module names: versioned or not; unknown fn -> Enosys
        assert!(is_p2_module("wasi:sockets/tcp@0.2.0"));
        assert!(is_p2_module("wasi:sockets/instance"));
        assert!(!is_p2_module("wasi:sockets/udp"));
        assert_eq!(
            lookup("wasi:sockets/tcp@0.2.0", "connect"),
            WASI2Op::SockTcpConnect
        );
        assert_eq!(lookup("wasi:sockets/tcp", "nope"), WASI2Op::Enosys);
        assert_eq!(
            lookup("wasi:sockets/ip-name-lookup@0.2.0", "resolve"),
            WASI2Op::Enosys
        );
    }

    #[test]
    fn exit_unwinds_and_enosys() {
        let inst = mem_instance();
        let mut be = Mock::new();
        let (_, r) = run(WASI2Op::Exit, &inst, &[i32v(7)], &mut be);
        assert!(matches!(r, Err(Error::Exit(7))));
        let (res, _) = run(WASI2Op::Enosys, &inst, &[], &mut be);
        assert_eq!(res, vec![i32v(errno::NOSYS as i32)]);
    }
}
