//! WASI backend for WASM guests in the host runner: stdio on the host
//! process, guest args passed through, no filesystem access yet (the
//! moosk-VFS-backed backend lands with the hosted-core stage).

use std::io::{Read, Write};

use moos_wasm::wasi::{errno, SharedBackend, WASIBackend};

/// WASI preview1 standard fds.
const STDIN_FD: u32 = 0;
const STDOUT_FD: u32 = 1;
const STDERR_FD: u32 = 2;

/// Stdio-only WASI backend: fd 0/1/2 map to the host process's stdio, guest
/// args come from the runner argv, everything else is ENOSYS/BADF.
pub struct StdioWASI {
    args: Vec<Vec<u8>>,
}

/// Shared backend handle for a guest run with the given guest args
/// (argv[1..] of the runner, i.e. without the module path).
pub fn backend(args: &[String]) -> SharedBackend {
    std::rc::Rc::new(std::cell::RefCell::new(StdioWASI {
        args: args.iter().map(|a| a.clone().into_bytes()).collect(),
    }))
}

impl WASIBackend for StdioWASI {
    fn write(&mut self, fd: u32, buf: &[u8]) -> u32 {
        match fd {
            STDOUT_FD => match std::io::stdout().write_all(buf) {
                Ok(()) => errno::SUCCESS,
                Err(_) => errno::IO,
            },
            STDERR_FD => match std::io::stderr().write_all(buf) {
                Ok(()) => errno::SUCCESS,
                Err(_) => errno::IO,
            },
            _ => errno::BADF,
        }
    }

    fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<u32, u32> {
        if fd == STDIN_FD {
            return std::io::stdin()
                .read(buf)
                .map(|n| n as u32)
                .map_err(|_| errno::IO);
        }
        Err(errno::BADF)
    }

    fn close(&mut self, fd: u32) -> u32 {
        if fd <= STDERR_FD {
            errno::SUCCESS
        } else {
            errno::BADF
        }
    }

    fn seek(&mut self, _fd: u32, _offset: i64, _whence: u8, _new_offset: &mut u64) -> u32 {
        errno::NOSYS
    }

    fn now_nanos(&mut self, _clock_id: u32) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
    }

    fn random(&mut self, buf: &mut [u8]) {
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            let _ = f.read_exact(buf);
        }
    }

    fn args(&self) -> Vec<Vec<u8>> {
        self.args.clone()
    }

    fn environ(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }
}
