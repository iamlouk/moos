//! `moos-wasm` command-line interface: the host-side tool driving the
//! engine (decode/validate one-shots + the resident `serve` line protocol
//! used by runwast.py). Errors go to stderr with a non-zero exit code.
//!
//! Serve protocol (one request line in, one response line out):
//!   load ID FILE            -> ok | err MSG        (decode+validate+instantiate)
//!   validate FILE           -> ok | bad MSG
//!   register NAME_HEX ID    -> ok | err MSG        (wast `register`)
//!   invoke ID FIELD_HEX ARGS -> ok t:v ... | trap NAME | err MSG
//!   get ID FIELD_HEX        -> ok t:v | err MSG    (exported global)
//!   set ID FIELD_HEX [t:v]  -> ok | err MSG
//!   free ID                 -> ok | err MSG
//! Field/module names are hex-encoded ("--" = empty name); ARGS is
//! "t:v,t:v,..." or "-"; values are i32/i64 unsigned decimal, f32/f64 raw
//! bit patterns, funcref/externref as null or a number.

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
    /// (WASI preview1); exit code is the guest's `proc_exit` code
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

#[derive(Clone, Copy, Debug, Default, clap::ValueEnum)]
enum Backend {
    #[default]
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
            let bytes = read(file)?;
            let m = moos_wasm::binary::decode(&bytes)?;
            print!("{}", m.dump());
            Ok(())
        }
        Cmd::Validate { file } => {
            let bytes = read(file)?;
            let m = moos_wasm::binary::decode(&bytes)?;
            moos_wasm::validate::validate(&m)?;
            println!("ok");
            Ok(())
        }
        Cmd::Run { file } => run_module(file),
        Cmd::Serve { backend } => serve(*backend),
    }
}

fn read(file: &PathBuf) -> Result<Vec<u8>, Error> {
    std::fs::read(file)
        .map_err(|e| Error::Host(format!("{}: {}", file.display(), e)))
}

// ============================================================================
// serve — resident line protocol
// ============================================================================

/// std WASI preview1 backend for the host tool: fd 1/2 to stdout/stderr,
/// fd 0 from stdin, clock from the system, random from /dev/urandom,
/// empty args/environ (quiet, like the C tool's serve mode).
struct StdWasi;

impl moos_wasm::wasi::WasiBackend for StdWasi {
    fn write(&mut self, fd: u32, buf: &[u8]) -> u32 {
        use std::io::Write;
        let r = match fd {
            1 => std::io::stdout().write_all(buf),
            2 => std::io::stderr().write_all(buf),
            _ => return 8, // EBADF
        };
        match r {
            Ok(()) => 0,
            Err(_) => 29, // EIO
        }
    }

    fn read(&mut self, fd: u32, buf: &mut [u8]) -> u32 {
        use std::io::Read;
        if fd != 0 {
            return 8; // EBADF
        }
        match std::io::stdin().read(buf) {
            Ok(_) => 0,
            Err(_) => 29, // EIO
        }
    }

    fn close(&mut self, _fd: u32) -> u32 {
        0
    }

    fn seek(&mut self, _fd: u32, _offset: i64, _whence: u8, _new_offset: &mut u64) -> u32 {
        52 // ENOSYS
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
    std::rc::Rc::new(std::cell::RefCell::new(StdWasi))
}

/// One-shot: load + instantiate + invoke `_start`.
fn run_module(file: &PathBuf) -> Result<(), Error> {
    let bytes = read(file)?;
    let mut store = Store::new();
    store.set_wasi(std_wasi());
    store.load_module("main", &bytes)?;
    let inst = store.get_instance("main").unwrap().clone();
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
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut store = Store::new();
    store.set_wasi(std_wasi());
    store.set_jit(matches!(backend, Backend::JIT));
    store.set_jit(matches!(backend, Backend::JIT));
    let io_err = |e: std::io::Error| Error::Host(format!("io: {}", e));
    let mut line = String::new();
    loop {
        line.clear();
        if stdin.lock().read_line(&mut line).map_err(io_err)? == 0 {
            break; // EOF
        }
        let resp = handle_line(&mut store, line.trim_end());
        writeln!(out, "{}", resp).map_err(io_err)?;
        out.flush().map_err(io_err)?;
    }
    Ok(())
}

/// One request line -> one response line.
fn handle_line(store: &mut Store, line: &str) -> String {
    let toks: Vec<&str> = line.split_whitespace().take(5).collect();
    if toks.is_empty() || toks[0].starts_with('#') {
        return String::new();
    }
    match toks[0] {
        "load" if toks.len() >= 3 => match read_bytes(toks[2]).and_then(|b| store.load_module(toks[1], &b)) {
            Ok(()) => "ok".to_string(),
            Err(e) => format!("err {}", e),
        },
        "validate" if toks.len() >= 2 => {
            match read_bytes(toks[1])
                .and_then(|b| moos_wasm::binary::decode(&b))
                .and_then(|m| moos_wasm::validate::validate(&m).map(|_| m))
            {
                Ok(_) => "ok".to_string(),
                Err(e) => format!("bad {}", e),
            }
        }
        "register" if toks.len() >= 3 => {
            match decode_field(toks[1]).and_then(|name| {
                store
                    .register(core::str::from_utf8(&name).map_err(|_| {
                        Error::Host("register name is not UTF-8".into())
                    })?, toks[2])
            }) {
                Ok(()) => "ok".to_string(),
                Err(e) => format!("err {}", e),
            }
        }
        "invoke" if toks.len() >= 4 => {
            let Some(inst) = store.get_instance(toks[1]).cloned() else {
                return format!("err no instance '{}'", toks[1]);
            };
            let field = match decode_field(toks[2]) {
                Ok(f) => f,
                Err(e) => return format!("err {}", e),
            };
            let args = match parse_val_list(toks[3]) {
                Ok(a) => a,
                Err(e) => return format!("err {}", e),
            };
            let name = String::from_utf8_lossy(&field).into_owned();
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
                Err(e) => format!("err {}", e),
            }
        }
        "get" if toks.len() >= 3 => {
            let Some(inst) = store.get_instance(toks[1]).cloned() else {
                return format!("err no instance '{}'", toks[1]);
            };
            let field = match decode_field(toks[2]) {
                Ok(f) => f,
                Err(e) => return format!("err {}", e),
            };
            let name = String::from_utf8_lossy(&field).into_owned();
            match store.get_global_export(&inst, &name) {
                Ok(v) => format!("ok {}", fmt_val(v)),
                Err(e) => format!("err {}", e),
            }
        }
        "set" if toks.len() >= 3 => {
            let Some(inst) = store.get_instance(toks[1]).cloned() else {
                return format!("err no instance '{}'", toks[1]);
            };
            let field = match decode_field(toks[2]) {
                Ok(f) => f,
                Err(e) => return format!("err {}", e),
            };
            let name = String::from_utf8_lossy(&field).into_owned();
            let v = match toks.get(3) {
                None => return "err bad value".to_string(),
                Some(tv) => match parse_val(tv) {
                    Ok(v) => v,
                    Err(e) => return format!("err {}", e),
                },
            };
            match store.set_global_export(&inst, &name, v) {
                Ok(()) => "ok".to_string(),
                Err(e) => format!("err {}", e),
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

fn read_bytes(path: &str) -> Result<Vec<u8>, Error> {
    std::fs::read(path).map_err(|e| Error::Host(format!("cannot read {}: {}", path, e)))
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
    if b.len() % 2 != 0 {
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
        "i32" => Ok(Val::I32(
            v.parse::<u64>().map_err(|_| bad())? as u32 as i32,
        )),
        "i64" => Ok(Val::I64(v.parse::<u64>().map_err(|_| bad())? as i64)),
        "f32" => Ok(Val::F32(
            v.parse::<u64>().map_err(|_| bad())? as u32,
        )),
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
