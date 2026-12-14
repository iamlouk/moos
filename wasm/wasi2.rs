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
        WASI2Op::GetRandomBytes => {
            let len = pop_i32(stack) as u32;
            let ptr = pop_i32(stack) as u32;
            if !wasi::buf_in_bounds(inst, ptr, len) {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            }
            let mut buf = alloc::vec![0u8; len as usize];
            be.random(&mut buf);
            if !wasi::mem_write(inst, ptr, &buf) {
                push_i32(stack, errno::FAULT as i32);
                return Ok(());
            }
            push_i32(stack, errno::SUCCESS as i32);
        }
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
        WASI2Op::Enosys => push_i32(stack, errno::NOSYS as i32),
    }
    Ok(())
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

    struct Mock {
        written: Vec<u8>,
        files: Vec<(u32, Vec<u8>)>, // fd -> content
        next_fd: u32,
    }

    impl Mock {
        fn new() -> Mock {
            Mock {
                written: Vec::new(),
                files: vec![(4, b"file-data".to_vec())],
                next_fd: 5,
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
    fn exit_unwinds_and_enosys() {
        let inst = mem_instance();
        let mut be = Mock::new();
        let (_, r) = run(WASI2Op::Exit, &inst, &[i32v(7)], &mut be);
        assert!(matches!(r, Err(Error::Exit(7))));
        let (res, _) = run(WASI2Op::Enosys, &inst, &[], &mut be);
        assert_eq!(res, vec![i32v(errno::NOSYS as i32)]);
    }
}
