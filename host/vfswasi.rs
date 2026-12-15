//! vfswasi.rs — WASI backend for WASM guests in the host runner, backed by
//! the HOSTED MOOSK VFS (not the host FS directly): every filesystem call
//! goes through the hosted syscall layer (moos_host_syscall -> sys_call ->
//! vfs), with the hostfs mount at /share as the preopen dir. This is the
//! user-decided WASI mode for moos-host: the moosk VFS in the runner.

use moos_wasm::wasi::{errno, SharedBackend, WASIBackend};
use moos_wasm::wasi2::{oflags as p2oflags, rights, FIRST_FILE_FD, PREOPEN_FD};

use crate::hosted;

/// WASI preview1 standard fds.
const STDIN_FD: u32 = 0;
const STDOUT_FD: u32 = 1;
const STDERR_FD: u32 = 2;

/// The moosk path the preopen dir (wasi2 PREOPEN_FD) maps to: the runner
/// mounts the CWD's host dir there.
const PREOPEN_PATH: &str = "/share";

/// One open guest file behind a wasm fd: the moosk fd from the hosted
/// syscall layer.
struct VfsFile {
    moosk_fd: i64,
}

/// WASI backend over the hosted moosk VFS via the syscall layer.
pub struct VfsWASI {
    files: Vec<(u32, VfsFile)>,
    next_fd: u32,
    args: Vec<Vec<u8>>,
}

pub fn backend(args: &[String]) -> SharedBackend {
    std::rc::Rc::new(std::cell::RefCell::new(VfsWASI {
        files: Vec::new(),
        next_fd: FIRST_FILE_FD,
        args: args.iter().map(|a| a.clone().into_bytes()).collect(),
    }))
}

/// Stage a path into the user window scratch and open it through the
/// hosted syscall layer.
fn vfs_open(path: &[u8], moosk_flags: i64) -> i64 {
    let (p, len) = hosted::stage(path);
    hosted::syscall(hosted::SYS_OPEN, p as i64, len as i64, moosk_flags, 0)
}

impl VfsWASI {
    fn slot(&mut self, fd: u32) -> Option<&mut VfsFile> {
        self.files
            .iter_mut()
            .find(|(f, _)| *f == fd)
            .map(|(_, e)| e)
    }
}

impl VfsWASI {
    /// wasm fd -> moosk fd (stdio passes through, files go via the table)
    fn map_fd(&self, fd: u32) -> i64 {
        match fd {
            STDIN_FD | STDOUT_FD | STDERR_FD => fd as i64,
            _ => self
                .files
                .iter()
                .find(|(f, _)| *f == fd)
                .map(|(_, e)| e.moosk_fd)
                .unwrap_or(-9), // EBADF
        }
    }
}

impl WASIBackend for VfsWASI {
    fn write(&mut self, fd: u32, buf: &[u8]) -> u32 {
        let mfd = self.map_fd(fd);
        let rc = hosted::syscall(
            hosted::SYS_WRITE,
            mfd,
            buf.as_ptr() as i64,
            buf.len() as i64,
            0,
        );
        if rc == buf.len() as i64 {
            errno::SUCCESS
        } else if rc < 0 {
            (-rc) as u32
        } else {
            errno::IO
        }
    }

    fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<u32, u32> {
        let mfd = self.map_fd(fd);
        let rc = hosted::syscall(
            hosted::SYS_READ,
            mfd,
            buf.as_mut_ptr() as i64,
            buf.len() as i64,
            0,
        );
        if rc < 0 {
            Err((-rc) as u32)
        } else {
            Ok(rc as u32)
        }
    }

    fn close(&mut self, fd: u32) -> u32 {
        if fd <= STDERR_FD {
            return errno::SUCCESS;
        }
        let Some(e) = self.slot(fd) else {
            return errno::BADF;
        };
        let rc = hosted::syscall(hosted::SYS_CLOSE, e.moosk_fd, 0, 0, 0);
        self.files.retain(|(f, _)| *f != fd);
        if rc == 0 {
            errno::SUCCESS
        } else {
            (-rc) as u32
        }
    }

    fn seek(&mut self, fd: u32, offset: i64, whence: u8, new_offset: &mut u64) -> u32 {
        // stdio is not seekable
        if fd <= STDERR_FD {
            return errno::INVAL;
        }
        let mfd = self.map_fd(fd);
        // WASI whence 0/1/2 == linux SEEK_SET/CUR/END == MOOSK_SEEK_*
        let rc = hosted::syscall(hosted::SYS_SEEK, mfd, offset, whence as i64, 0);
        if rc < 0 {
            (-rc) as u32
        } else {
            *new_offset = rc as u64;
            errno::SUCCESS
        }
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
        self.args.clone()
    }

    fn environ(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }

    fn path_open(
        &mut self,
        dir_fd: u32,
        path: &[u8],
        oflags: u32,
        rights_base: u64,
        _fdflags: u32,
    ) -> Result<u32, u32> {
        if dir_fd != PREOPEN_FD {
            return Err(errno::BADF);
        }
        let mut full = PREOPEN_PATH.as_bytes().to_vec();
        if !path.starts_with(b"/") {
            full.push(b'/');
        }
        full.extend_from_slice(path);
        let want_read = rights_base & rights::FD_READ != 0;
        let want_write = rights_base & rights::FD_WRITE != 0;
        let mut moosk_flags = if want_read && want_write {
            hosted::O_RDWR
        } else if want_write {
            hosted::O_WRONLY
        } else {
            hosted::O_RDONLY
        };
        if oflags & p2oflags::CREAT != 0 {
            moosk_flags |= hosted::O_CREAT;
        }
        if oflags & p2oflags::DIRECTORY != 0 {
            // directory open: the fd iterates via SYS_READDIR (fd-readdir)
            moosk_flags |= hosted::O_DIRECTORY;
        }
        let rc = vfs_open(&full, moosk_flags);
        if rc < 0 {
            return Err((-rc) as u32);
        }
        let fd = self.next_fd.max(FIRST_FILE_FD);
        self.next_fd = fd + 1;
        self.files.push((fd, VfsFile { moosk_fd: rc }));
        Ok(fd)
    }
}
