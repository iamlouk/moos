#![allow(clippy::upper_case_acronyms)]
//! `moos-wasm` CLI: decode/validate one-shots + the resident `serve` line

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use moos_wasm::interp::{Store, Val};
use moos_wasm::Error;

/// moos(k) WebAssembly engine — host CLI tool
#[derive(Parser)]
#[command(name = "moos-wasm", version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Decode a .wasm file and print a module summary
    Dump {
        /// wasm module file
        file: PathBuf,
    },
    /// Decode + validate a .wasm file (exit 0 = valid)
    Validate {
        /// wasm module file
        file: PathBuf,
    },
    /// Load + instantiate a .wasm file and invoke its `_start` export
    /// (WASI preview1 + the preview2 surface); exit code is the guest's
    /// exit code
    Run {
        /// wasm module file
        file: PathBuf,
    },
    /// Resident line protocol on stdio, driven by runwast.py
    /// (`load ID FILE`, `invoke ID FIELD ARGS`, `validate FILE`, ...)
    Serve {
        /// execution backend
        #[arg(long, default_value = "interp")]
        backend: Backend,
    },
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum Backend {
    Interp,
    JIT,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", e);
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<(), Error> {
    match &cli.cmd {
        Cmd::Dump { file } => {
            let bytes = read_file(file)?;
            let m = moos_wasm::binary::decode(&bytes)?;
            print!("{}", m.dump());
            Ok(())
        }
        Cmd::Validate { file } => {
            let bytes = read_file(file)?;
            let m = moos_wasm::binary::decode(&bytes)?;
            moos_wasm::validate::validate(&m)?;
            println!("ok");
            Ok(())
        }
        Cmd::Run { file } => run_module(file),
        Cmd::Serve { backend } => serve(*backend),
    }
}

fn read_file(path: &std::path::Path) -> Result<Vec<u8>, Error> {
    std::fs::read(path).map_err(|e| Error::Host(format!("{}: {}", path.display(), e)))
}

/// WASI preview1 standard fds.
const STDIN_FD: u32 = 0;
const STDOUT_FD: u32 = 1;
const STDERR_FD: u32 = 2;

/// One open host file behind a guest fd (fds >= FIRST_FILE_FD; 0-2 are
/// stdio, 3 is the preopen dir — see wasi2.rs).
struct HostFile {
    file: std::fs::File,
    off: u64,
    /// host path of this open (dir fds use it as their dirfd base)
    path: PathBuf,
    /// true for directory fds (the cookie is the entry index into a fresh
    /// read_dir on every call, so entries created after the open show up)
    is_dir: bool,
}

/// Map a host io error to a WASI errno.
fn io_errno(e: &std::io::Error) -> u32 {
    use moos_wasm::wasi::errno;
    match e.kind() {
        std::io::ErrorKind::NotFound => errno::NOENT,
        std::io::ErrorKind::PermissionDenied => errno::ACCES,
        std::io::ErrorKind::AlreadyExists => errno::EXIST,
        std::io::ErrorKind::DirectoryNotEmpty => errno::NOTEMPTY,
        std::io::ErrorKind::IsADirectory => errno::ISDIR,
        _ => errno::IO,
    }
}

/// wasip2 filetype of a host path (no symlink distinction: file_type() of a
/// symlink is the link itself, so use metadata() to follow).
fn host_filetype(md: &std::fs::Metadata) -> u8 {
    use moos_wasm::wasi::filetype;
    if md.is_dir() {
        filetype::DIRECTORY
    } else if md.is_file() {
        filetype::REGULAR_FILE
    } else if md.is_symlink() {
        filetype::SYMBOLIC_LINK
    } else {
        filetype::UNKNOWN
    }
}

/// A filestat from host metadata (ino/dev/nlink/times only where the host
/// exposes them; zeros elsewhere).
fn host_filestat(md: &std::fs::Metadata) -> moos_wasm::wasi::Filestat {
    use moos_wasm::wasi::Filestat;
    let mut st = Filestat {
        filetype: host_filetype(md),
        size: md.len(),
        nlink: 1,
        ..Default::default()
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        st.dev = md.dev();
        st.ino = md.ino();
        st.nlink = md.nlink();
        let ns = |t: std::io::Result<std::time::SystemTime>| {
            t.ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0)
        };
        st.mtim = ns(md.modified());
        st.atim = ns(md.accessed());
        st.ctim = ns(md.created());
    }
    st
}

/// Host WASI backend: fd1/2 out, fd0 in, open files via path-open on the
/// host FS rooted at `MOOS_WASM_P2_ROOT` (default "."), system clock,
/// /dev/urandom, empty args/environ.
struct StdWASI {
    files: Vec<(u32, HostFile)>,
    next_fd: u32,
    root: PathBuf,
}

impl StdWASI {
    fn slot(&mut self, fd: u32) -> Option<&mut HostFile> {
        self.files
            .iter_mut()
            .find(|(f, _)| *f == fd)
            .map(|(_, e)| e)
    }

    /// Base dir of a dirfd: the preopen (fd 3) is the root, any open
    /// directory fd is its own host path (multiple preopens).
    fn dir_base(&self, dir_fd: u32) -> Result<PathBuf, u32> {
        use moos_wasm::wasi::errno;
        if dir_fd == moos_wasm::wasi2::PREOPEN_FD {
            return Ok(self.root.clone());
        }
        match self.files.iter().find(|(f, _)| *f == dir_fd) {
            Some((_, e)) if e.is_dir => Ok(e.path.clone()),
            Some((_, _)) => Err(errno::NOTDIR),
            None => Err(errno::BADF),
        }
    }

    /// Resolve a guest path against a dirfd to a host path under the root.
    fn resolve(&self, dir_fd: u32, path: &[u8]) -> Result<PathBuf, u32> {
        use moos_wasm::wasi::errno;
        let Ok(pstr) = std::str::from_utf8(path) else {
            return Err(errno::INVAL);
        };
        let mut full = self.dir_base(dir_fd)?;
        full.push(pstr.trim_start_matches('/'));
        Ok(full)
    }
}

impl moos_wasm::wasi::WASIBackend for StdWASI {
    fn write(&mut self, fd: u32, buf: &[u8]) -> u32 {
        use moos_wasm::wasi::errno;
        use std::io::Write;
        match fd {
            STDOUT_FD => match std::io::stdout().write_all(buf) {
                Ok(()) => errno::SUCCESS,
                Err(_) => errno::IO,
            },
            STDERR_FD => match std::io::stderr().write_all(buf) {
                Ok(()) => errno::SUCCESS,
                Err(_) => errno::IO,
            },
            _ => match self.slot(fd) {
                None => errno::BADF,
                Some(e) => {
                    use std::io::Seek;
                    let r = e
                        .file
                        .seek(std::io::SeekFrom::Start(e.off))
                        .and_then(|_| e.file.write_all(buf));
                    match r {
                        Ok(()) => {
                            e.off += buf.len() as u64;
                            errno::SUCCESS
                        }
                        Err(_) => errno::IO,
                    }
                }
            },
        }
    }

    fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<u32, u32> {
        use moos_wasm::wasi::errno;
        use std::io::Read;
        if fd == STDIN_FD {
            return std::io::stdin()
                .read(buf)
                .map(|n| n as u32)
                .map_err(|_| errno::IO);
        }
        match self.slot(fd) {
            None => Err(errno::BADF),
            Some(e) => {
                use std::io::Seek;
                let r = e
                    .file
                    .seek(std::io::SeekFrom::Start(e.off))
                    .and_then(|_| e.file.read(buf));
                match r {
                    Ok(n) => {
                        e.off += n as u64;
                        Ok(n as u32)
                    }
                    Err(_) => Err(errno::IO),
                }
            }
        }
    }

    fn close(&mut self, fd: u32) -> u32 {
        use moos_wasm::wasi::errno;
        if fd <= STDERR_FD {
            return errno::SUCCESS;
        }
        let n = self.files.len();
        self.files.retain(|(f, _)| *f != fd);
        if self.files.len() != n {
            errno::SUCCESS
        } else {
            errno::BADF
        }
    }

    fn seek(&mut self, fd: u32, offset: i64, whence: u8, new_offset: &mut u64) -> u32 {
        use moos_wasm::wasi::errno;
        if fd <= STDERR_FD {
            return errno::NOSYS;
        }
        let Some(e) = self.slot(fd) else {
            return errno::BADF;
        };
        let base: u64 = match whence {
            0 => 0,                                               // SET
            1 => e.off,                                           // CUR
            2 => e.file.metadata().map(|m| m.len()).unwrap_or(0), // END
            _ => return errno::INVAL,
        };
        let new = base as i64 + offset;
        if new < 0 {
            return errno::INVAL;
        }
        e.off = new as u64;
        *new_offset = e.off;
        errno::SUCCESS
    }

    fn path_open(
        &mut self,
        dir_fd: u32,
        path: &[u8],
        oflags: u32,
        rights_base: u64,
        _fdflags: u32,
    ) -> Result<u32, u32> {
        use moos_wasm::wasi::errno;
        use moos_wasm::wasi2::{oflags as p2oflags, rights, FIRST_FILE_FD};
        let full = self.resolve(dir_fd, path)?;
        if oflags & p2oflags::DIRECTORY != 0 {
            // open a directory as a new dirfd (a further "preopen")
            return match std::fs::File::open(&full).and_then(|f| f.metadata().map(|md| (f, md))) {
                Ok((file, md)) if md.is_dir() => {
                    let fd = self.next_fd.max(FIRST_FILE_FD);
                    self.next_fd = fd + 1;
                    self.files.push((
                        fd,
                        HostFile {
                            file,
                            off: 0,
                            path: full,
                            is_dir: true,
                        },
                    ));
                    Ok(fd)
                }
                Ok(_) => Err(errno::NOTDIR),
                Err(e) => Err(io_errno(&e)),
            };
        }
        let want_read = rights_base & rights::FD_READ != 0;
        let want_write = rights_base & rights::FD_WRITE != 0;
        let mut oo = std::fs::OpenOptions::new();
        if want_read && want_write {
            oo.read(true).write(true);
        } else if want_write {
            oo.write(true);
        } else {
            oo.read(true);
        }
        if oflags & p2oflags::CREAT != 0 {
            oo.create(true);
        }
        if oflags & p2oflags::EXCL != 0 {
            oo.create_new(true);
        }
        if oflags & p2oflags::TRUNC != 0 {
            oo.truncate(true);
        }
        match oo.open(&full) {
            Ok(file) => {
                let fd = self.next_fd.max(FIRST_FILE_FD);
                self.next_fd = fd + 1;
                self.files.push((
                    fd,
                    HostFile {
                        file,
                        off: 0,
                        path: full,
                        is_dir: false,
                    },
                ));
                Ok(fd)
            }
            Err(e) => Err(io_errno(&e)),
        }
    }

    fn readdir(&mut self, fd: u32, cookie: u64) -> Result<Option<(u64, u8, Vec<u8>)>, u32> {
        use moos_wasm::wasi::errno;
        let dir = if fd == moos_wasm::wasi2::PREOPEN_FD {
            self.root.clone()
        } else {
            let Some(e) = self.slot(fd) else {
                return Err(errno::BADF);
            };
            if !e.is_dir {
                return Err(errno::NOTDIR);
            }
            e.path.clone()
        };
        // fresh listing per call: entries created after the open show up
        let entries = std::fs::read_dir(&dir).map_err(|e| io_errno(&e))?;
        let mut idx = cookie;
        for entry in entries {
            if idx > 0 {
                idx -= 1;
                continue;
            }
            let entry = entry.map_err(|e| io_errno(&e))?;
            let md = entry.metadata().map_err(|e| io_errno(&e))?;
            let name = entry
                .file_name()
                .into_string()
                .unwrap_or_default()
                .into_bytes();
            return Ok(Some((cookie + 1, host_filetype(&md), name)));
        }
        Ok(None)
    }

    fn fd_filestat_get(&mut self, fd: u32) -> Result<moos_wasm::wasi::Filestat, u32> {
        use moos_wasm::wasi::errno;
        if fd == moos_wasm::wasi2::PREOPEN_FD {
            let md = std::fs::metadata(&self.root).map_err(|e| io_errno(&e))?;
            return Ok(host_filestat(&md));
        }
        match self.slot(fd) {
            None => Err(errno::BADF),
            Some(e) => e
                .file
                .metadata()
                .map(|md| host_filestat(&md))
                .map_err(|e| io_errno(&e)),
        }
    }

    fn fd_filestat_set_size(&mut self, fd: u32, size: u64) -> Result<(), u32> {
        use moos_wasm::wasi::errno;
        // the same three answers as the kernel backend: a descriptor with no
        // size is ENOSYS, a directory EISDIR, and only an fd naming no open
        // file is EBADF
        if fd < moos_wasm::wasi2::PREOPEN_FD {
            return Err(errno::NOSYS);
        }
        if fd == moos_wasm::wasi2::PREOPEN_FD {
            return Err(errno::ISDIR);
        }
        match self.slot(fd) {
            None => Err(errno::BADF),
            Some(e) if e.is_dir => Err(errno::ISDIR),
            Some(e) => e.file.set_len(size).map_err(|e| io_errno(&e)),
        }
    }

    fn path_filestat_get(
        &mut self,
        dir_fd: u32,
        _flags: u32,
        path: &[u8],
    ) -> Result<moos_wasm::wasi::Filestat, u32> {
        let full = self.resolve(dir_fd, path)?;
        std::fs::metadata(&full)
            .map(|md| host_filestat(&md))
            .map_err(|e| io_errno(&e))
    }

    fn path_create_directory(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let full = self.resolve(dir_fd, path)?;
        std::fs::create_dir(&full).map_err(|e| io_errno(&e))
    }

    fn path_unlink_file(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let full = self.resolve(dir_fd, path)?;
        if std::fs::metadata(&full)
            .map(|m| m.is_dir())
            .unwrap_or(false)
        {
            return Err(moos_wasm::wasi::errno::ISDIR);
        }
        std::fs::remove_file(&full).map_err(|e| io_errno(&e))
    }

    fn path_remove_directory(&mut self, dir_fd: u32, path: &[u8]) -> Result<(), u32> {
        let full = self.resolve(dir_fd, path)?;
        if !std::fs::metadata(&full)
            .map(|m| m.is_dir())
            .unwrap_or(false)
        {
            return Err(moos_wasm::wasi::errno::NOTDIR);
        }
        std::fs::remove_dir(&full).map_err(|e| io_errno(&e))
    }

    fn path_rename(
        &mut self,
        old_dir_fd: u32,
        old_path: &[u8],
        new_dir_fd: u32,
        new_path: &[u8],
    ) -> Result<(), u32> {
        let old = self.resolve(old_dir_fd, old_path)?;
        let new = self.resolve(new_dir_fd, new_path)?;
        std::fs::rename(&old, &new).map_err(|e| io_errno(&e))
    }

    fn now_nanos(&mut self, _clock_id: u32) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
    }

    fn random(&mut self, buf: &mut [u8]) {
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            use std::io::Read;
            let _ = f.read_exact(buf);
        }
    }

    fn args(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }

    fn environ(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }
}

fn std_wasi() -> moos_wasm::wasi::SharedBackend {
    let root = std::env::var("MOOS_WASM_P2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    std::rc::Rc::new(std::cell::RefCell::new(StdWASI {
        files: Vec::new(),
        next_fd: moos_wasm::wasi2::FIRST_FILE_FD,
        root,
    }))
}

/// One-shot: load + instantiate + invoke `_start`.
fn run_module(file: &std::path::Path) -> Result<(), Error> {
    let bytes = read_file(file)?;
    let mut store = Store::new();
    store.set_wasi(std_wasi());
    store.load_module("main", &bytes)?;
    let inst = store
        .get_instance("main")
        .cloned()
        .ok_or_else(|| Error::Host("load_module did not register the instance".into()))?;
    match store.invoke_export(&inst, "_start", &[]) {
        Ok(_) => Ok(()),
        Err(Error::Exit(code)) => std::process::exit(code as i32),
        Err(e) => Err(e),
    }
}

fn serve(backend: Backend) -> Result<(), Error> {
    if matches!(backend, Backend::JIT) && cfg!(not(target_arch = "aarch64")) {
        return Err(Error::Host("jit backend: arm64 only for now".into()));
    }
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut store = Store::new();
    store.set_wasi(std_wasi());
    store.set_jit(matches!(backend, Backend::JIT));
    let io_err = |e: std::io::Error| Error::Host(format!("io: {}", e));
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line).map_err(io_err)? == 0 {
            break; // EOF
        }
        let resp = handle_line(&mut store, line.trim_end());
        writeln!(out, "{}", resp).map_err(io_err)?;
        out.flush().map_err(io_err)?;
    }
    Ok(())
}

/// Error message without the category prefix (serve lines carry their own
/// "err "/"bad " prefix; runwast.py never matches on them).
fn msg_of(e: &Error) -> String {
    match e {
        Error::Host(msg) | Error::Decode(msg) | Error::Validate(msg) => msg.clone(),
        other => other.to_string(),
    }
}

/// Serve error line: single "err " prefix.
fn serve_err(e: &Error) -> String {
    format!("err {}", msg_of(e))
}

/// One request line -> one response line.
fn handle_line(store: &mut Store, line: &str) -> String {
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.is_empty() || toks[0].starts_with('#') {
        return String::new();
    }
    match toks[0] {
        "load" if toks.len() >= 3 => {
            match read_file(std::path::Path::new(toks[2]))
                .and_then(|b| store.load_module(toks[1], &b))
            {
                Ok(()) => "ok".to_string(),
                Err(e) => serve_err(&e),
            }
        }
        "validate" if toks.len() >= 2 => {
            match read_file(std::path::Path::new(toks[1]))
                .and_then(|b| moos_wasm::binary::decode(&b))
                .and_then(|m| moos_wasm::validate::validate(&m).map(|_| m))
            {
                Ok(_) => "ok".to_string(),
                Err(e) => format!("bad {}", msg_of(&e)),
            }
        }
        "register" if toks.len() >= 3 => {
            match decode_field(toks[1]).and_then(|name| {
                store.register(
                    core::str::from_utf8(&name)
                        .map_err(|_| Error::Host("register name is not UTF-8".into()))?,
                    toks[2],
                )
            }) {
                Ok(()) => "ok".to_string(),
                Err(e) => serve_err(&e),
            }
        }
        "invoke" if toks.len() >= 4 => {
            let (inst, name) = match resolve_export(store, toks[1], toks[2]) {
                Ok(x) => x,
                Err(e) => return e,
            };
            let args = match parse_val_list(toks[3]) {
                Ok(a) => a,
                Err(e) => return serve_err(&e),
            };
            match store.invoke_export(&inst, &name, &args) {
                Ok(vals) => {
                    let mut s = String::from("ok");
                    for v in vals {
                        s.push(' ');
                        s.push_str(&fmt_val(v));
                    }
                    s
                }
                Err(Error::Trap(t)) => format!("trap {}", t),
                Err(Error::Exit(code)) => format!("exit {}", code),
                Err(e) => serve_err(&e),
            }
        }
        "get" if toks.len() >= 3 => {
            let (inst, name) = match resolve_export(store, toks[1], toks[2]) {
                Ok(x) => x,
                Err(e) => return e,
            };
            match store.get_global_export(&inst, &name) {
                Ok(v) => format!("ok {}", fmt_val(v)),
                Err(e) => serve_err(&e),
            }
        }
        "set" if toks.len() >= 3 => {
            let (inst, name) = match resolve_export(store, toks[1], toks[2]) {
                Ok(x) => x,
                Err(e) => return e,
            };
            let v = match toks.get(3) {
                None => return "err bad value".to_string(),
                Some(tv) => match parse_val(tv) {
                    Ok(v) => v,
                    Err(e) => return serve_err(&e),
                },
            };
            match store.set_global_export(&inst, &name, v) {
                Ok(()) => "ok".to_string(),
                Err(e) => serve_err(&e),
            }
        }
        "free" if toks.len() >= 2 => {
            if store.remove_instance(toks[1]) {
                "ok".to_string()
            } else {
                "err no instance".to_string()
            }
        }
        _ => "err bad command".to_string(),
    }
}

/// Resolve `ID FIELD_HEX` to (instance, export name); Err is the full
/// protocol error line. Shared by the invoke/get/set arms.
fn resolve_export(
    store: &Store,
    id_tok: &str,
    field_tok: &str,
) -> Result<(std::rc::Rc<moos_wasm::interp::Instance>, String), String> {
    let Some(inst) = store.get_instance(id_tok).cloned() else {
        return Err(format!("err no instance '{}'", id_tok));
    };
    let field = decode_field(field_tok).map_err(|e| serve_err(&e))?;
    let name = String::from_utf8_lossy(&field).into_owned();
    Ok((inst, name))
}

/// "--" is the empty name; anything else must be valid hex.
fn decode_field(tok: &str) -> Result<Vec<u8>, Error> {
    if tok == "--" {
        return Ok(Vec::new());
    }
    fn hexdigit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }
    let b = tok.as_bytes();
    if !b.len().is_multiple_of(2) {
        return Err(Error::Host("bad field hex".into()));
    }
    let mut out = Vec::with_capacity(b.len() / 2);
    for pair in b.chunks(2) {
        let (hi, lo) = (hexdigit(pair[0]), hexdigit(pair[1]));
        match (hi, lo) {
            (Some(h), Some(l)) => out.push((h << 4) | l),
            _ => return Err(Error::Host("bad field hex".into())),
        }
    }
    Ok(out)
}

/// "t:v,t:v,..." or "-" -> argument list.
fn parse_val_list(list: &str) -> Result<Vec<Val>, Error> {
    if list == "-" {
        return Ok(Vec::new());
    }
    list.split(',').map(parse_val).collect()
}

fn parse_val(tv: &str) -> Result<Val, Error> {
    let (t, v) = tv
        .split_once(':')
        .ok_or_else(|| Error::Host("bad value (want type:value)".into()))?;
    let bad = || Error::Host(format!("bad value '{}'", tv));
    match t {
        "i32" => Ok(Val::I32(v.parse::<u64>().map_err(|_| bad())? as u32 as i32)),
        "i64" => Ok(Val::I64(v.parse::<u64>().map_err(|_| bad())? as i64)),
        "f32" => Ok(Val::F32(v.parse::<u64>().map_err(|_| bad())? as u32)),
        "f64" => Ok(Val::F64(v.parse::<u64>().map_err(|_| bad())?)),
        "funcref" => Ok(if v == "null" {
            Val::FuncRef(None)
        } else {
            // real hostrefs are not supported; presence is observable only
            Val::FuncRef(Some(u32::MAX))
        }),
        "externref" => Ok(if v == "null" {
            Val::ExternRef(0)
        } else {
            Val::ExternRef(v.parse::<u64>().map_err(|_| bad())?)
        }),
        _ => Err(bad()),
    }
}

/// wast2json conventions: i32/i64 unsigned decimal, f32/f64 raw bit patterns,
/// funcref as ref:null|nonnull, externref as the host integer.
fn fmt_val(v: Val) -> String {
    match v {
        Val::I32(x) => format!("i32:{}", x as u32),
        Val::I64(x) => format!("i64:{}", x as u64),
        Val::F32(b) => format!("f32:{}", b),
        Val::F64(b) => format!("f64:{}", b),
        Val::FuncRef(f) => {
            if f.is_some() {
                "ref:nonnull".to_string()
            } else {
                "ref:null".to_string()
            }
        }
        Val::ExternRef(h) => format!("extern:{}", h),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// memory.grow failure is -1 with the size unchanged — never an OOM
    /// panic (a guest asking for more memory than exists must get -1).
    #[test]
    fn memory_grow_past_limit_is_minus_one() {
        use moos_wasm::interp::Memory;
        let mut m = Memory::new(1, Some(2)).unwrap();
        assert_eq!(m.grow(2), -1, "past the declared max");
        assert_eq!(m.size_pages(), 1, "failed grow must not change the size");
        assert_eq!(m.grow(1), 1, "grow within the max succeeds");
        assert_eq!(m.size_pages(), 2);
        assert_eq!(m.grow(1), -1, "past MAX_PAGES-adjacent max still -1");
        let mut big = Memory::new(1, None).unwrap();
        assert_eq!(big.grow(u32::MAX), -1, "past the 4 GiB spec limit");
        assert_eq!(big.size_pages(), 1);
    }

    /// Protocol values: parse -> fmt (i32/i64 unsigned decimal, f32/f64
    /// raw bit patterns; funcref prints as ref:null|nonnull).
    #[test]
    fn val_wire_roundtrip() {
        // (parse input, value, fmt output)
        let cases: [(&str, Val, &str); 9] = [
            ("i32:0", Val::I32(0), "i32:0"),
            ("i32:4294967295", Val::I32(-1), "i32:4294967295"),
            (
                "i64:18446744073709551615",
                Val::I64(-1),
                "i64:18446744073709551615",
            ),
            ("f32:0", Val::F32(0), "f32:0"),
            ("f32:3223322624", Val::F32(0xC020_0000), "f32:3223322624"), // -2.5 bits
            (
                "f64:4609434218613702656",
                Val::F64(0x3FF8_0000_0000_0000),
                "f64:4609434218613702656",
            ), // 1.5
            ("funcref:null", Val::FuncRef(None), "ref:null"),
            ("externref:0", Val::ExternRef(0), "extern:0"),
            ("externref:123", Val::ExternRef(123), "extern:123"),
        ];
        for (s, v, out) in cases {
            let parsed = parse_val(s).unwrap();
            assert_eq!(parsed, v, "parse of {}", s);
            assert_eq!(fmt_val(parsed), out, "fmt of {}", s);
        }
        // non-null funcref is only observable as "nonnull"
        assert_eq!(fmt_val(parse_val("funcref:5").unwrap()), "ref:nonnull");
        assert_eq!(fmt_val(Val::FuncRef(Some(3))), "ref:nonnull");
    }

    #[test]
    fn val_parse_rejects_garbage() {
        for bad in [
            "i32:xyz", "i32:-1",  // wire format is unsigned decimal
            "f64:1.5", // raw bits, not a float literal
            "i128:1", "i32", "",
        ] {
            assert!(parse_val(bad).is_err(), "accepted {:?}", bad);
        }
        assert!(parse_val_list("-").unwrap().is_empty());
        assert_eq!(parse_val_list("i32:1,i64:2").unwrap().len(), 2);
    }

    #[test]
    fn field_hex_decode() {
        assert_eq!(decode_field("--").unwrap(), Vec::<u8>::new());
        assert_eq!(decode_field("6d").unwrap(), b"m".to_vec());
        assert_eq!(decode_field("4142").unwrap(), b"AB".to_vec());
        assert!(decode_field("zz").is_err());
        assert!(decode_field("abc").is_err()); // odd length
    }
}

#[cfg(test)]
mod lit {
    //! Drive the lit/FileCheck suite under tests/wasm from `cargo test`
    //! (all lit tests of the repo live in the root tests/ dir; each Rust
    //! crate has this one #[test] driver pointing at its area).
    use std::path::PathBuf;
    use std::process::Command;

    #[test]
    fn lit_filecheck_suite() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let lit_dir = manifest.parent().unwrap().join("tests").join("wasm");

        let llvm_dir = std::env::var("MOOS_LLVM_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                manifest
                    .parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("llvm-project")
            });
        let lit_py = llvm_dir.join("llvm/utils/lit/lit.py");
        assert!(
            lit_py.exists(),
            "lit not found at {} (set MOOS_LLVM_DIR to the LLVM checkout)",
            lit_py.display()
        );

        let output = Command::new("python3")
            .arg(&lit_py)
            .arg("-v")
            .arg(&lit_dir)
            .env(
                "MOOS_WASM_BIN",
                std::env::var("CARGO_BIN_EXE_moos-wasm").unwrap_or_else(|_| {
                    manifest
                        .parent()
                        .unwrap()
                        .join("build/host/wasm/debug/moos-wasm")
                        .to_string_lossy()
                        .into_owned()
                }),
            )
            .env("MOOS_LLVM_BIN", llvm_dir.join("build/rel+deb/bin"))
            .output()
            .expect("failed to spawn lit");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        print!("{}", stdout);
        eprint!("{}", stderr);

        let parse_count = |prefix: &str| {
            stdout
                .lines()
                .find_map(|l| {
                    let rest = l.trim().strip_prefix(prefix)?.trim_start();
                    let rest = rest.strip_prefix(':')?;
                    rest.split_whitespace().next()?.parse::<u64>().ok()
                })
                .unwrap_or(0)
        };
        let failed = parse_count("Failed");
        let xpass = parse_count("Unexpectedly Passed");
        let discovered = stdout
            .lines()
            .find_map(|l| {
                l.trim()
                    .strip_prefix("Total Discovered Tests:")
                    .and_then(|rest| rest.trim().parse::<u64>().ok())
            })
            .unwrap_or(0);
        assert!(discovered > 0, "lit discovered no tests");
        assert_eq!(failed, 0, "lit suite has {} failing test(s)", failed);
        assert_eq!(xpass, 0, "lit suite has {} XPASS test(s)", xpass);
    }
}
