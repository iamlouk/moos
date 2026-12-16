//! Raw bindings to the moosk syscall interface (lib/moosk/moosk/syscall.hh):
//! one `syscall4` inline-asm stub per arch (identical register convention to
//! the C header) plus a thin safe-ish API over the full MOOSK_SYS_* surface.
//! All errors are negative MOOSK_E* return codes — there is no errno global.

use core::arch::asm;

use crate::{lift, Error};

// syscall numbers, shared across all moos arches (MOOSK_SYS_* in syscall.hh)
pub const SYS_WRITE: i64 = 1;
pub const SYS_EXIT: i64 = 2;
pub const SYS_READ: i64 = 3;
pub const SYS_OPEN: i64 = 4;
pub const SYS_CLOSE: i64 = 5;
pub const SYS_MKDIR: i64 = 6;
pub const SYS_MMAP: i64 = 7;
pub const SYS_CHDIR: i64 = 8;
pub const SYS_GETCWD: i64 = 9;
pub const SYS_FSTAT: i64 = 10;
pub const SYS_STAT: i64 = 11;
pub const SYS_POLL: i64 = 12;
pub const SYS_TIME: i64 = 13;
pub const SYS_CONFIG_GET: i64 = 14;
pub const SYS_CONFIG_SET: i64 = 15;
pub const SYS_ENV_GET: i64 = 16;
pub const SYS_ENV_SET: i64 = 17;
pub const SYS_ENV_LIST: i64 = 18;
pub const SYS_SPAWN: i64 = 19;
pub const SYS_WAIT: i64 = 20;
pub const SYS_FUTEX_WAIT: i64 = 21;
pub const SYS_FUTEX_WAKE: i64 = 22;
pub const SYS_THREAD_CREATE: i64 = 23;
pub const SYS_CAP_GET: i64 = 24;
pub const SYS_CAP_DROP: i64 = 25;
pub const SYS_PIPE: i64 = 26;
pub const SYS_SPAWN2: i64 = 27;
pub const SYS_SEEK: i64 = 28;
pub const SYS_READDIR: i64 = 29;
pub const SYS_PPOLL: i64 = 30;
pub const SYS_MUNMAP: i64 = 31;
pub const SYS_SOCKET: i64 = 32;
pub const SYS_BIND: i64 = 33;
pub const SYS_LISTEN: i64 = 34;
pub const SYS_ACCEPT: i64 = 35;
pub const SYS_CONNECT: i64 = 36;
pub const SYS_SEND: i64 = 37;
pub const SYS_RECV: i64 = 38;
pub const SYS_UNLINK: i64 = 39;
pub const SYS_RENAME: i64 = 40;
pub const SYS_TRUNCATE: i64 = 41;

// sockets (IP/TCP only); CLOSE is the shared SYS_CLOSE
pub const AF_INET: i64 = 2;
pub const SOCK_STREAM: i64 = 1;
pub const IPPROTO_TCP: i64 = 6;

// poll(2)-ish event bits (linux values, MOOSK_POLL* in syscall.hh)
pub const POLLIN: i16 = 0x001;
pub const POLLOUT: i16 = 0x004;
pub const POLLERR: i16 = 0x008;
pub const POLLHUP: i16 = 0x010;
pub const POLLNVAL: i16 = 0x020;

// open(2)-ish flags (linux values, 9P2000.L compatible)
pub const O_RDONLY: i64 = 0;
pub const O_WRONLY: i64 = 1;
pub const O_RDWR: i64 = 2;
pub const O_CREAT: i64 = 0o100;
pub const O_DIRECTORY: i64 = 0o200000;

// lseek(2)-ish whence values (MOOSK_SEEK_* in syscall.hh)
pub const SEEK_SET: i64 = 0;
pub const SEEK_CUR: i64 = 1;
pub const SEEK_END: i64 = 2;

// mmap: anonymous only for now; the kernel picks the address
pub const PROT_READ: i64 = 0x1;
pub const PROT_WRITE: i64 = 0x2;
pub const MAP_ANON: i64 = 0x20;

/// moosk::strref (view<const char>): a (ptr, len) pair, 16 bytes on LP64.
/// Nothing in the moosk ABI is NUL-terminated; every string crosses as one.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct StrRef {
    pub ptr: *const u8,
    pub len: u32,
}

impl StrRef {
    pub fn from_bytes(s: &[u8]) -> Self {
        StrRef {
            ptr: s.as_ptr(),
            len: s.len() as u32,
        }
    }

    pub fn from_str_ref(s: &str) -> Self {
        Self::from_bytes(s.as_bytes())
    }

    /// # Safety
    /// ptr/len must name a readable slice of len bytes.
    pub unsafe fn as_slice(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.ptr, self.len as usize) }
    }
}

/// struct moosk_stat
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Stat {
    pub size: u64,
    pub mode: u32,
}

pub const S_IFDIR: u32 = 0o40000;

/// struct moosk_pollfd (linux struct pollfd layout)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PollFd {
    pub fd: i32,
    pub events: i16,  // requested POLL* mask
    pub revents: i16, // filled in by the kernel
}

/// struct moosk_timespec
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Timespec {
    pub tv_sec: i64,
    pub tv_nsec: i64,
}

/// struct moosk_spawn2_args
#[repr(C)]
pub struct Spawn2Args {
    pub argv: *const StrRef,
    pub argc: i64,
    pub src0: i64, // caller fd to dup into the child as fd 3 (-1 = none)
    pub src1: i64, // caller fd to dup into the child as fd 4 (-1 = none)
}

/// struct moosk_sockaddr_in — fields host byte order, no NULs anywhere.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SockaddrIn {
    pub sin_family: u16, // AF_INET
    pub sin_port: u16,   // host byte order
    pub sin_addr: u32,   // host byte order IPv4; 0 = INADDR_ANY
}

impl SockaddrIn {
    pub fn inet(addr: u32, port: u16) -> Self {
        SockaddrIn {
            sin_family: AF_INET as u16,
            sin_port: port,
            sin_addr: addr,
        }
    }
}

/// The one raw syscall: nr in the arch's syscall-number register, args in
/// the first four arg registers, result in the first return register.
/// Mirrors moosk_syscall4 in syscall.hh exactly.
///
/// # Safety
/// The syscall must be valid for the running moosk kernel; pointer args
/// must name live user memory of the given length.
#[cfg(target_arch = "riscv64")]
pub unsafe fn syscall4(n: i64, a: i64, b: i64, c: i64, d: i64) -> i64 {
    let ret: i64;
    unsafe {
        asm!(
            "ecall",
            inout("a0") a => ret,
            in("a1") b,
            in("a2") c,
            in("a3") d,
            in("a7") n,
            options(nostack)
        );
    }
    ret
}

#[cfg(target_arch = "aarch64")]
/// # Safety
/// see the riscv64 variant above
pub unsafe fn syscall4(n: i64, a: i64, b: i64, c: i64, d: i64) -> i64 {
    let ret: i64;
    unsafe {
        // brk, not svc: the host runner is a user process of the host OS,
        // whose kernel owns svc (see lib/moosk/moosk/syscall.hh).
        asm!(
            "brk #0",
            inout("x0") a => ret,
            in("x1") b,
            in("x2") c,
            in("x3") d,
            in("x8") n,
            options(nostack)
        );
    }
    ret
}

#[cfg(target_arch = "x86_64")]
/// # Safety
/// see the riscv64 variant above
pub unsafe fn syscall4(n: i64, a: i64, b: i64, c: i64, d: i64) -> i64 {
    let ret: i64;
    unsafe {
        asm!(
            "int 0x80",
            inout("rax") n => ret,
            in("rdi") a,
            in("rsi") b,
            in("rdx") c,
            in("r10") d,
            options(nostack)
        );
    }
    ret
}

pub fn raw_write(fd: i64, buf: *const u8, len: usize) -> i64 {
    unsafe { syscall4(SYS_WRITE, fd, buf as i64, len as i64, 0) }
}

pub fn raw_read(fd: i64, buf: *mut u8, len: usize) -> i64 {
    unsafe { syscall4(SYS_READ, fd, buf as i64, len as i64, 0) }
}

pub fn raw_open(path: StrRef, flags: i64) -> i64 {
    unsafe { syscall4(SYS_OPEN, path.ptr as i64, path.len as i64, flags, 0) }
}

pub fn raw_close(fd: i64) -> i64 {
    unsafe { syscall4(SYS_CLOSE, fd, 0, 0, 0) }
}

pub fn raw_mkdir(path: StrRef) -> i64 {
    unsafe { syscall4(SYS_MKDIR, path.ptr as i64, path.len as i64, 0, 0) }
}

pub fn raw_mmap(addr: usize, len: usize, prot: i64, flags: i64) -> i64 {
    unsafe { syscall4(SYS_MMAP, addr as i64, len as i64, prot, flags) }
}

pub fn raw_munmap(addr: usize, len: usize) -> i64 {
    unsafe { syscall4(SYS_MUNMAP, addr as i64, len as i64, 0, 0) }
}

pub fn raw_chdir(path: StrRef) -> i64 {
    unsafe { syscall4(SYS_CHDIR, path.ptr as i64, path.len as i64, 0, 0) }
}

pub fn raw_getcwd(buf: *mut u8, len: usize) -> i64 {
    unsafe { syscall4(SYS_GETCWD, buf as i64, len as i64, 0, 0) }
}

pub fn raw_fstat(fd: i64, st: *mut Stat) -> i64 {
    unsafe { syscall4(SYS_FSTAT, fd, st as i64, 0, 0) }
}

pub fn raw_stat(path: StrRef, st: *mut Stat) -> i64 {
    unsafe { syscall4(SYS_STAT, path.ptr as i64, path.len as i64, st as i64, 0) }
}

pub fn raw_truncate(fd: i64, size: i64) -> i64 {
    unsafe { syscall4(SYS_TRUNCATE, fd, size, 0, 0) }
}

pub fn raw_poll(fds: *mut PollFd, nfds: i64, timeout_ms: i64) -> i64 {
    unsafe { syscall4(SYS_POLL, fds as i64, nfds, timeout_ms, 0) }
}

pub fn raw_ppoll(fds: *mut PollFd, nfds: i64, timeout: *const Timespec, sigmask: *const u8) -> i64 {
    unsafe { syscall4(SYS_PPOLL, fds as i64, nfds, timeout as i64, sigmask as i64) }
}

pub fn raw_now_ms() -> i64 {
    unsafe { syscall4(SYS_TIME, 0, 0, 0, 0) }
}

pub fn raw_config_get(name: StrRef, val: *mut u8, cap: usize) -> i64 {
    unsafe {
        syscall4(
            SYS_CONFIG_GET,
            name.ptr as i64,
            name.len as i64,
            val as i64,
            cap as i64,
        )
    }
}

pub fn raw_config_set(name: StrRef, value: StrRef) -> i64 {
    unsafe {
        syscall4(
            SYS_CONFIG_SET,
            name.ptr as i64,
            name.len as i64,
            value.ptr as i64,
            value.len as i64,
        )
    }
}

pub fn raw_env_get(key: StrRef, val: *mut u8, cap: usize) -> i64 {
    unsafe {
        syscall4(
            SYS_ENV_GET,
            key.ptr as i64,
            key.len as i64,
            val as i64,
            cap as i64,
        )
    }
}

pub fn raw_env_set(key: StrRef, value: StrRef) -> i64 {
    unsafe {
        syscall4(
            SYS_ENV_SET,
            key.ptr as i64,
            key.len as i64,
            value.ptr as i64,
            value.len as i64,
        )
    }
}

pub fn raw_env_list(buf: *mut u8, cap: usize) -> i64 {
    unsafe { syscall4(SYS_ENV_LIST, buf as i64, cap as i64, 0, 0) }
}

pub fn raw_spawn(path: StrRef, argv: *const StrRef, argc: i64) -> i64 {
    unsafe {
        syscall4(
            SYS_SPAWN,
            path.ptr as i64,
            path.len as i64,
            argv as i64,
            argc,
        )
    }
}

pub fn raw_wait(id: i64) -> i64 {
    unsafe { syscall4(SYS_WAIT, id, 0, 0, 0) }
}

pub fn raw_futex_wait(word: *mut u32, expected: u32, timeout_ms: u32) -> i64 {
    unsafe {
        syscall4(
            SYS_FUTEX_WAIT,
            word as i64,
            expected as i64,
            timeout_ms as i64,
            0,
        )
    }
}

pub fn raw_futex_wake(word: *mut u32, n: i64) -> i64 {
    unsafe { syscall4(SYS_FUTEX_WAKE, word as i64, n, 0, 0) }
}

pub fn raw_thread_create(entry: usize, arg: u64, ustack_top: usize) -> i64 {
    unsafe {
        syscall4(
            SYS_THREAD_CREATE,
            entry as i64,
            arg as i64,
            ustack_top as i64,
            0,
        )
    }
}

pub fn raw_cap_get() -> i64 {
    unsafe { syscall4(SYS_CAP_GET, 0, 0, 0, 0) }
}

pub fn raw_cap_drop(mask: u64) -> i64 {
    unsafe { syscall4(SYS_CAP_DROP, mask as i64, 0, 0, 0) }
}

pub fn raw_pipe(out: *mut i64) -> i64 {
    unsafe { syscall4(SYS_PIPE, out as i64, 0, 0, 0) }
}

pub fn raw_spawn2(path: StrRef, args: *const Spawn2Args) -> i64 {
    unsafe { syscall4(SYS_SPAWN2, path.ptr as i64, path.len as i64, args as i64, 0) }
}

pub fn raw_seek(fd: i64, off: i64, whence: i64) -> i64 {
    unsafe { syscall4(SYS_SEEK, fd, off, whence, 0) }
}

pub fn raw_readdir(fd: i64, cookie: *mut u64, name: *mut u8, cap: usize) -> i64 {
    unsafe { syscall4(SYS_READDIR, fd, cookie as i64, name as i64, cap as i64) }
}

pub fn raw_unlink(path: StrRef) -> i64 {
    unsafe { syscall4(SYS_UNLINK, path.ptr as i64, path.len as i64, 0, 0) }
}

pub fn raw_rename(old: StrRef, new: StrRef) -> i64 {
    unsafe {
        syscall4(
            SYS_RENAME,
            old.ptr as i64,
            old.len as i64,
            new.ptr as i64,
            new.len as i64,
        )
    }
}

pub fn raw_socket(domain: i64, type_: i64, proto: i64) -> i64 {
    unsafe { syscall4(SYS_SOCKET, domain, type_, proto, 0) }
}

pub fn raw_bind(fd: i64, addr: *const SockaddrIn) -> i64 {
    unsafe { syscall4(SYS_BIND, fd, addr as i64, 0, 0) }
}

pub fn raw_listen(fd: i64, backlog: i64) -> i64 {
    unsafe { syscall4(SYS_LISTEN, fd, backlog, 0, 0) }
}

pub fn raw_accept(fd: i64, peer_addr: *mut SockaddrIn) -> i64 {
    unsafe { syscall4(SYS_ACCEPT, fd, peer_addr as i64, 0, 0) }
}

pub fn raw_connect(fd: i64, addr: *const SockaddrIn) -> i64 {
    unsafe { syscall4(SYS_CONNECT, fd, addr as i64, 0, 0) }
}

pub fn raw_send(fd: i64, buf: *const u8, len: usize, flags: i64) -> i64 {
    unsafe { syscall4(SYS_SEND, fd, buf as i64, len as i64, flags) }
}

pub fn raw_recv(fd: i64, buf: *mut u8, len: usize, flags: i64) -> i64 {
    unsafe { syscall4(SYS_RECV, fd, buf as i64, len as i64, flags) }
}

pub fn raw_exit(code: i64) -> ! {
    unsafe { syscall4(SYS_EXIT, code, 0, 0, 0) };
    unreachable!()
}

pub fn write(fd: i64, buf: &[u8]) -> Result<usize, Error> {
    lift(raw_write(fd, buf.as_ptr(), buf.len())).map(|n| n as usize)
}

pub fn read(fd: i64, buf: &mut [u8]) -> Result<usize, Error> {
    lift(raw_read(fd, buf.as_mut_ptr(), buf.len())).map(|n| n as usize)
}

pub fn open(path: &str, flags: i64) -> Result<i64, Error> {
    lift(raw_open(StrRef::from_str_ref(path), flags))
}

pub fn close(fd: i64) -> Result<(), Error> {
    lift(raw_close(fd)).map(|_| ())
}

pub fn mkdir(path: &str) -> Result<(), Error> {
    lift(raw_mkdir(StrRef::from_str_ref(path))).map(|_| ())
}

pub fn unlink(path: &str) -> Result<(), Error> {
    lift(raw_unlink(StrRef::from_str_ref(path))).map(|_| ())
}

/// Move `old` to `new`, replacing an existing dest where the backend can.
pub fn rename(old: &str, new: &str) -> Result<(), Error> {
    lift(raw_rename(
        StrRef::from_str_ref(old),
        StrRef::from_str_ref(new),
    ))
    .map(|_| ())
}

/// lseek(2)-ish: returns the new offset.
pub fn seek(fd: i64, offset: i64, whence: i64) -> Result<i64, Error> {
    lift(raw_seek(fd, offset, whence))
}

/// readdir(2)-ish: one entry name into `name` (no NUL), `cookie` is in/out;
/// returns the name length, 0 at the end of the directory.
pub fn readdir(fd: i64, cookie: &mut u64, name: &mut [u8]) -> Result<usize, Error> {
    lift(raw_readdir(fd, cookie, name.as_mut_ptr(), name.len())).map(|n| n as usize)
}

/// Anonymous mmap; the kernel picks the address.
pub fn mmap(len: usize, prot: i64, flags: i64) -> Result<*mut u8, Error> {
    lift(raw_mmap(0, len, prot, flags)).map(|a| a as *mut u8)
}

/// Release a page-aligned [addr, addr+len) range previously returned by
/// mmap; unmapped pages inside the range are skipped.
pub fn munmap(addr: *mut u8, len: usize) -> Result<(), Error> {
    lift(raw_munmap(addr as usize, len)).map(|_| ())
}

pub fn chdir(path: &str) -> Result<(), Error> {
    lift(raw_chdir(StrRef::from_str_ref(path))).map(|_| ())
}

/// Returns the cwd length written (no NUL).
pub fn getcwd(buf: &mut [u8]) -> Result<usize, Error> {
    lift(raw_getcwd(buf.as_mut_ptr(), buf.len())).map(|n| n as usize)
}

/// ftruncate(2)-ish: set an open file's size (shrink or grow); the fd's
/// offset is unchanged.
pub fn truncate(fd: i64, size: u64) -> Result<(), Error> {
    lift(raw_truncate(fd, size as i64)).map(|_| ())
}

pub fn fstat(fd: i64) -> Result<Stat, Error> {
    let mut st = Stat::default();
    lift(raw_fstat(fd, &mut st))?;
    Ok(st)
}

pub fn stat(path: &str) -> Result<Stat, Error> {
    let mut st = Stat::default();
    lift(raw_stat(StrRef::from_str_ref(path), &mut st))?;
    Ok(st)
}

/// poll(2)-ish over a pollfd slice: the kernel fills in each entry's
/// revents. Returns the number of entries with nonzero revents, 0 on
/// timeout. timeout_ms < 0 waits forever, 0 is nonblocking.
pub fn poll(fds: &mut [PollFd], timeout_ms: i64) -> Result<i64, Error> {
    lift(raw_poll(fds.as_mut_ptr(), fds.len() as i64, timeout_ms))
}

/// ppoll(2)-ish: like [`poll`], timeout as a timespec (None = wait
/// forever). No sigmask: moosk has no signal infrastructure yet, the
/// kernel returns -MOOSK_ENOSYS for a non-NULL one.
pub fn ppoll(fds: &mut [PollFd], timeout: Option<&Timespec>) -> Result<i64, Error> {
    let ts = timeout.copied().unwrap_or(Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    });
    let tsp = if timeout.is_some() {
        &ts as *const Timespec
    } else {
        core::ptr::null()
    };
    lift(raw_ppoll(
        fds.as_mut_ptr(),
        fds.len() as i64,
        tsp,
        core::ptr::null(),
    ))
}

/// Monotonic ms since boot.
pub fn now_ms() -> i64 {
    raw_now_ms()
}

/// Returns the value length written into buf (no NUL).
pub fn config_get(name: &str, val: &mut [u8]) -> Result<usize, Error> {
    lift(raw_config_get(
        StrRef::from_str_ref(name),
        val.as_mut_ptr(),
        val.len(),
    ))
    .map(|n| n as usize)
}

pub fn config_set(name: &str, value: &str) -> Result<(), Error> {
    lift(raw_config_set(
        StrRef::from_str_ref(name),
        StrRef::from_str_ref(value),
    ))
    .map(|_| ())
}

pub fn env_get(key: &str, val: &mut [u8]) -> Result<usize, Error> {
    lift(raw_env_get(
        StrRef::from_str_ref(key),
        val.as_mut_ptr(),
        val.len(),
    ))
    .map(|n| n as usize)
}

pub fn env_set(key: &str, value: &str) -> Result<(), Error> {
    lift(raw_env_set(
        StrRef::from_str_ref(key),
        StrRef::from_str_ref(value),
    ))
    .map(|_| ())
}

/// env_list wire format: [u16 key_len][u16 val_len][key][val] entries.
/// Returns the total byte count written into buf.
pub fn env_list(buf: &mut [u8]) -> Result<usize, Error> {
    lift(raw_env_list(buf.as_mut_ptr(), buf.len())).map(|n| n as usize)
}

/// Spawn another user ELF as a child task; returns its task id (> 0).
/// Every spawn must be paired with exactly one wait on the id.
pub fn spawn(path: &str, argv: &[StrRef]) -> Result<i64, Error> {
    lift(raw_spawn(
        StrRef::from_str_ref(path),
        argv.as_ptr(),
        argv.len() as i64,
    ))
}

/// Block until the child spawned with this id exits; returns its exit code.
pub fn wait(id: i64) -> Result<i64, Error> {
    lift(raw_wait(id))
}

pub fn futex_wait(word: &mut u32, expected: u32, timeout_ms: u32) -> Result<(), Error> {
    lift(raw_futex_wait(word as *mut u32, expected, timeout_ms)).map(|_| ())
}

pub fn futex_wake(word: &mut u32, n: i64) -> Result<i64, Error> {
    lift(raw_futex_wake(word as *mut u32, n))
}

pub fn thread_create(entry: usize, arg: u64, ustack_top: usize) -> Result<i64, Error> {
    lift(raw_thread_create(entry, arg, ustack_top))
}

/// Capability mask of the calling task (MOOSK_CAP_* bits).
pub fn cap_get() -> u64 {
    raw_cap_get() as u64
}

/// Irreversibly drop capability bits; returns the new mask.
pub fn cap_drop(mask: u64) -> u64 {
    raw_cap_drop(mask) as u64
}

/// Create a pipe: returns (read fd, write fd).
pub fn pipe() -> Result<(i64, i64), Error> {
    let mut out = [0i64; 2];
    lift(raw_pipe(out.as_mut_ptr()))?;
    Ok((out[0], out[1]))
}

pub fn spawn2(path: &str, args: &Spawn2Args) -> Result<i64, Error> {
    lift(raw_spawn2(StrRef::from_str_ref(path), args))
}

pub fn exit(code: i64) -> ! {
    raw_exit(code)
}

/// socket(2)-ish: AF_INET + SOCK_STREAM (+ 0 or IPPROTO_TCP). Returns the
/// new fd, or Err (NoDev without a virtio-net device).
pub fn socket() -> Result<i64, Error> {
    lift(raw_socket(AF_INET, SOCK_STREAM, IPPROTO_TCP))
}

/// bind(2)-ish: assign the socket a local addr/port (addr 0 = INADDR_ANY).
pub fn bind(fd: i64, addr: &SockaddrIn) -> Result<(), Error> {
    lift(raw_bind(fd, addr)).map(|_| ())
}

/// listen(2)-ish; backlog is accepted but ignored (one connection per
/// smoltcp listener).
pub fn listen(fd: i64, backlog: i64) -> Result<(), Error> {
    lift(raw_listen(fd, backlog)).map(|_| ())
}

/// accept(2)-ish: blocks until a connection arrives, returns the new fd
/// (the listening fd is consumed). peer_addr, when given, receives the
/// peer's address.
pub fn accept(fd: i64, peer_addr: Option<&mut SockaddrIn>) -> Result<i64, Error> {
    let p = match peer_addr {
        Some(a) => a as *mut SockaddrIn,
        None => core::ptr::null_mut(),
    };
    lift(raw_accept(fd, p))
}

/// connect(2)-ish: blocks until connected to addr (kernel-side timeout).
pub fn connect(fd: i64, addr: &SockaddrIn) -> Result<(), Error> {
    lift(raw_connect(fd, addr)).map(|_| ())
}

/// send(2)-ish on a socket fd; flags must be 0. Returns the byte count.
pub fn send(fd: i64, buf: &[u8]) -> Result<usize, Error> {
    lift(raw_send(fd, buf.as_ptr(), buf.len(), 0)).map(|n| n as usize)
}

/// recv(2)-ish on a socket fd; flags must be 0. Returns the byte count
/// (0 = the peer closed).
pub fn recv(fd: i64, buf: &mut [u8]) -> Result<usize, Error> {
    lift(raw_recv(fd, buf.as_mut_ptr(), buf.len(), 0)).map(|n| n as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strref_layout_matches_moosk() {
        // moosk::strref is { const char *pointer; unsigned length; pad }:
        // 16 bytes, 8-aligned on LP64 (ARGV_ENTRY in kernel/elf.cc).
        assert_eq!(core::mem::size_of::<StrRef>(), 16);
        assert_eq!(core::mem::align_of::<StrRef>(), 8);
        let s = StrRef::from_str_ref("hello");
        assert_eq!(s.len, 5);
        assert_eq!(unsafe { s.as_slice() }, b"hello");
    }

    #[test]
    fn spawn2_args_layout() {
        assert_eq!(core::mem::size_of::<Spawn2Args>(), 32);
    }

    #[test]
    fn sockaddr_in_layout() {
        // struct moosk_sockaddr_in: u16 family, u16 port, u32 addr = 8 bytes.
        assert_eq!(core::mem::size_of::<SockaddrIn>(), 8);
        assert_eq!(core::mem::align_of::<SockaddrIn>(), 4);
        let a = SockaddrIn::inet(0x0a00020f, 8080); // 10.0.2.15:8080 host order
        assert_eq!(a.sin_family, AF_INET as u16);
        assert_eq!(a.sin_port, 8080);
        assert_eq!(a.sin_addr, 0x0a00020f);
    }
}
