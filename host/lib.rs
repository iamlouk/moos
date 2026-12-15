//! moos-host — the moos(k) host runner: load and run moosk guest binaries
//! (WASM modules and moosk user ELFs) in-process in host user space, reusing
//! moosk-as-OS code compiled for the host.
//!
//! Flat crate root, Error enum at the root, acronyms capitalized (WASM, WASI,
//! CLI, JIT), like the other moos(k) Rust crates.
#![allow(clippy::upper_case_acronyms)]

use std::path::Path;

pub mod hosted;
pub mod vfswasi;
pub mod wasi;

/// Runner error type.
#[derive(Debug)]
pub enum Error {
    /// Host-side I/O or usage error.
    Host(String),
    /// The guest binary could not be read.
    Io(std::io::Error),
    /// The WASM engine reported an error (decode/validate/trap/host call).
    Wasm(moos_wasm::Error),
    /// `proc_exit`/moosk_exit — unwinds the guest with this exit code (not a
    /// failure; the CLI turns it into the process exit code).
    Exit(u32),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Host(msg) => write!(f, "host error: {}", msg),
            Error::Io(e) => write!(f, "io error: {}", e),
            Error::Wasm(e) => write!(f, "{}", e),
            Error::Exit(code) => write!(f, "exit {}", code),
        }
    }
}

impl From<moos_wasm::Error> for Error {
    fn from(e: moos_wasm::Error) -> Self {
        match e {
            moos_wasm::Error::Exit(code) => Error::Exit(code),
            other => Error::Wasm(other),
        }
    }
}

/// What kind of guest binary a file is, by magic bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestKind {
    Wasm,
    Elf,
}

/// Magic-byte sniffing: WASM starts with `\0asm`, a moosk user ELF with the
/// ELF magic. Anything else is not a guest we can run.
pub fn guest_kind(bytes: &[u8]) -> Option<GuestKind> {
    if bytes.starts_with(b"\0asm") {
        Some(GuestKind::Wasm)
    } else if bytes.starts_with(b"\x7fELF") {
        Some(GuestKind::Elf)
    } else {
        None
    }
}

pub fn read_guest(path: &Path) -> Result<Vec<u8>, Error> {
    std::fs::read(path).map_err(|e| Error::Host(format!("{}: {}", path.display(), e)))
}

/// Execution backend for WASM guests: JIT where the host arch has one
/// (arm64), interpreter otherwise.
#[derive(Clone, Copy, Debug, Default, clap::ValueEnum)]
pub enum Backend {
    #[default]
    Interp,
    Jit,
}

/// Boot the hosted moosk core in-process and run a builtin self-check
/// through the hosted syscall layer (write + a tmpfs round-trip), proving
/// the core boots to a prompt-less init on the host.
pub fn boot_selfcheck() -> Result<(), Error> {
    hosted::boot(None)?;
    hosted::register_run_task();
    hosted::write(1, b"moos-host: hosted core alive\n");
    // tmpfs round-trip via the hosted syscall layer, all pointer args
    // staged into the user VA window (the kernel's trust boundary)
    let path = b"/tmp/host-check.txt";
    let payload = b"hosted-vfs-ok\n";
    let (ppath, plen) = hosted::stage(path);
    let fd = hosted::syscall(
        hosted::SYS_OPEN,
        ppath as i64,
        plen as i64,
        hosted::O_WRONLY | hosted::O_CREAT,
        0,
    );
    if fd < 0 {
        return Err(Error::Host(format!("open /tmp failed: {}", fd)));
    }
    let (ppay, plen2) = hosted::stage_at(payload, 256);
    let w = hosted::syscall(hosted::SYS_WRITE, fd, ppay as i64, plen2 as i64, 0);
    hosted::syscall(hosted::SYS_CLOSE, fd, 0, 0, 0);
    let fd = hosted::syscall(
        hosted::SYS_OPEN,
        ppath as i64,
        plen as i64,
        hosted::O_RDONLY,
        0,
    );
    if fd < 0 {
        return Err(Error::Host(format!("reopen /tmp failed: {}", fd)));
    }
    let (pbuf, _) = hosted::stage_at(&[0u8; 64], 512);
    let n = hosted::syscall(hosted::SYS_READ, fd, pbuf as i64, 64, 0);
    hosted::syscall(hosted::SYS_CLOSE, fd, 0, 0, 0);
    let got = unsafe { std::slice::from_raw_parts(pbuf, if n > 0 { n as usize } else { 0 }) };
    if w != payload.len() as i64 || n < 0 || got != payload {
        return Err(Error::Host(format!(
            "tmpfs round-trip mismatch: w={} n={}",
            w, n
        )));
    }
    hosted::write(1, b"moos-host: tmpfs round-trip ok\n");
    // seek + readdir over the hosted VFS (/tmp), same staged-pointer drill
    let path = b"/tmp/fsops.txt";
    let payload = b"0123456789abcdef";
    let (ppath, plen) = hosted::stage(path);
    let fd = hosted::syscall(
        hosted::SYS_OPEN,
        ppath as i64,
        plen as i64,
        hosted::O_RDWR | hosted::O_CREAT,
        0,
    );
    if fd < 0 {
        return Err(Error::Host(format!("open /tmp/fsops.txt failed: {}", fd)));
    }
    let (ppay, plen2) = hosted::stage_at(payload, 256);
    let w = hosted::syscall(hosted::SYS_WRITE, fd, ppay as i64, plen2 as i64, 0);
    let pos = hosted::syscall(hosted::SYS_SEEK, fd, 4, hosted::SEEK_SET, 0);
    let (pbuf, _) = hosted::stage_at(&[0u8; 16], 512);
    let n = hosted::syscall(hosted::SYS_READ, fd, pbuf as i64, 4, 0);
    let end = hosted::syscall(hosted::SYS_SEEK, fd, 0, hosted::SEEK_END, 0);
    hosted::syscall(hosted::SYS_CLOSE, fd, 0, 0, 0);
    let got = unsafe { std::slice::from_raw_parts(pbuf, if n > 0 { n as usize } else { 0 }) };
    if w != payload.len() as i64 || pos != 4 || n != 4 || got != b"4567" || end != 16 {
        return Err(Error::Host(format!(
            "seek mismatch: w={} pos={} n={} got={:?} end={}",
            w, pos, n, got, end
        )));
    }
    // readdir /tmp: the file we just wrote must be listed
    let (pdir, dlen) = hosted::stage(b"/tmp");
    let dfd = hosted::syscall(
        hosted::SYS_OPEN,
        pdir as i64,
        dlen as i64,
        hosted::O_RDONLY | hosted::O_DIRECTORY,
        0,
    );
    if dfd < 0 {
        return Err(Error::Host(format!("open /tmp as dir failed: {}", dfd)));
    }
    let (pcookie, _) = hosted::stage_at(&[0u8; 8], 768);
    let (pname, _) = hosted::stage_at(&[0u8; 256], 784);
    unsafe { *(pcookie as *mut u64) = 0 };
    let mut found = false;
    loop {
        let n = hosted::syscall(
            hosted::SYS_READDIR,
            dfd,
            pcookie as i64,
            pname as i64,
            256,
        );
        if n < 0 {
            return Err(Error::Host(format!("readdir /tmp failed: {}", n)));
        }
        if n == 0 {
            break;
        }
        let name = unsafe { std::slice::from_raw_parts(pname, n as usize) };
        if name == b"fsops.txt" {
            found = true;
        }
    }
    hosted::syscall(hosted::SYS_CLOSE, dfd, 0, 0, 0);
    if !found {
        return Err(Error::Host("readdir /tmp: fsops.txt not listed".into()));
    }
    hosted::write(1, b"moos-host: seek+readdir ok\n");
    Ok(())
}

/// Run a WASM guest module: load + instantiate + invoke `_start` with WASI
/// (preview1 + the preview2 surface) over the hosted moosk VFS. Guest args
/// after the module path are passed through WASI `args`.
pub fn run_wasm(bytes: &[u8], args: &[String], backend: Backend) -> Result<(), Error> {
    if matches!(backend, Backend::Jit) && cfg!(not(target_arch = "aarch64")) {
        return Err(Error::Host("jit backend: arm64 host only for now".into()));
    }
    let mut store = moos_wasm::interp::Store::new();
    store.set_wasi(vfswasi::backend(args));
    store.set_jit(matches!(backend, Backend::Jit));
    store.load_module("main", bytes)?;
    let inst = store
        .get_instance("main")
        .cloned()
        .ok_or_else(|| Error::Host("load_module did not register the instance".into()))?;
    match store.invoke_export(&inst, "_start", &[]) {
        Ok(_) => Ok(()),
        Err(moos_wasm::Error::Exit(code)) => Err(Error::Exit(code)),
        Err(e) => Err(e.into()),
    }
}

/// Boot the hosted moosk core for a guest run and mount the CWD at /share
/// (the guest-visible share; WASI preopen and ELF guest paths resolve
/// through it).
pub fn boot_for_guest() -> Result<(), Error> {
    hosted::boot(None)?;
    hosted::register_run_task();
    let cwd = std::env::current_dir().map_err(|e| Error::Host(format!("cwd: {}", e)))?;
    hosted::mount_hostfs(cwd.to_str().unwrap(), "/share")?;
    Ok(())
}
