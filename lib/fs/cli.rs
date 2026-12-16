//! moos-fs host CLI: mount a .img file as a FUSE filesystem via fuser
//! (macFUSE on macOS), backed by the same nostd crate the kernel uses.
//! Usage: moos-fs mount <img> <mountpoint>

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use clap::{Parser, Subcommand};

use fuser::{
    FileAttr, FileType, Filesystem, MountOption, ReplyCreate, ReplyData, ReplyDirectory,
    ReplyEntry, ReplyOpen, ReplyWrite, Request,
};

use moos_fs::block::BlockDevice;
use moos_fs::ext2;
use moos_fs::fat16;
use moos_fs::fat32::{mkfs, sectors_for_mib};
use moos_fs::fs::{self, FileSystem};
use moos_fs::iso9660;
use moos_fs::Error;

/// moos(k) generic FS host tool — FUSE-mount a .img file (FS auto-detected)
#[derive(Parser)]
#[command(name = "moos-fs", version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Mount a disk image file at a mountpoint (macFUSE) until unmounted
    Mount { img: PathBuf, mnt: PathBuf },
    // Hidden fixture-generation helpers (used by the root Makefile to build
    // tests/fat32/fixtures/*.img as test deps; not part of the user surface).
    #[command(hide = true)]
    Mkfs {
        img: PathBuf,
        /// size in MiB
        #[arg(default_value_t = 64)]
        size_mib: u32,
    },
    #[command(hide = true)]
    Write {
        img: PathBuf,
        path: String,
        text: String,
    },
    #[command(hide = true)]
    Mkdir { img: PathBuf, path: String },
    #[command(hide = true)]
    MkfsFat16 {
        img: PathBuf,
        /// size in MiB
        #[arg(default_value_t = 32)]
        size_mib: u32,
    },
    #[command(hide = true)]
    MkfsExt2 { img: PathBuf },
    /// Pack a host directory tree into a read-only ISO9660 image
    #[command(hide = true)]
    MkfsIso9660 {
        img: PathBuf,
        src: PathBuf,
        /// size in MiB
        #[arg(default_value_t = 4)]
        size_mib: u32,
    },
    #[command(hide = true)]
    Ls {
        img: PathBuf,
        #[arg(default_value = "/")]
        path: String,
    },
    #[command(hide = true)]
    Cat { img: PathBuf, path: String },
    #[command(hide = true)]
    Rm { img: PathBuf, path: String },
    /// Set a file's size (shrink or grow); used by the fs lit tests
    #[command(hide = true)]
    Truncate {
        img: PathBuf,
        path: String,
        size: u64,
    },
}

/// .img-file-backed BlockDevice mock (512-byte sectors).
struct ImgFile {
    file: File,
    sectors: u64,
}

const SECTOR: u64 = 512;

impl ImgFile {
    fn open(path: &Path) -> Result<ImgFile, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|_| Error::Io)?;
        let sectors = file.metadata().map_err(|_| Error::Io)?.len() / SECTOR;
        Ok(ImgFile { file, sectors })
    }
}

impl BlockDevice for ImgFile {
    fn sector_size(&self) -> u32 {
        SECTOR as u32
    }
    fn num_sectors(&self) -> u64 {
        self.sectors
    }
    fn read_sectors(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        let off = lba.checked_mul(SECTOR).ok_or(Error::Io)?;
        self.file
            .seek(SeekFrom::Start(off))
            .map_err(|_| Error::Io)?;
        self.file.read_exact(buf).map_err(|_| Error::Io)
    }
    fn write_sectors(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        let off = lba.checked_mul(SECTOR).ok_or(Error::Io)?;
        self.file
            .seek(SeekFrom::Start(off))
            .map_err(|_| Error::Io)?;
        self.file.write_all(buf).map_err(|_| Error::Io)
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.file.sync_all().map_err(|_| Error::Io)
    }
}

const ROOT_INO: u64 = 1;

/// FUSE adapter over the path-based [`FileSystem`] trait: inodes are just
/// handles into a path table (the FS itself is path-keyed).
struct FuseFs {
    fs: Box<dyn FileSystem>,
    ino_to_path: HashMap<u64, String>,
    path_to_ino: HashMap<String, u64>,
    next_ino: u64,
}

impl FuseFs {
    fn new(fs: Box<dyn FileSystem>) -> Self {
        let mut ino_to_path = HashMap::new();
        let mut path_to_ino = HashMap::new();
        ino_to_path.insert(ROOT_INO, "/".to_string());
        path_to_ino.insert("/".to_string(), ROOT_INO);
        FuseFs {
            fs,
            ino_to_path,
            path_to_ino,
            next_ino: ROOT_INO + 1,
        }
    }

    fn path_of(&self, ino: u64) -> Option<&str> {
        self.ino_to_path.get(&ino).map(|s| s.as_str())
    }

    fn join(parent: &str, name: &OsStr) -> Option<String> {
        let name = name.to_str()?;
        if name.is_empty() || name.contains('/') {
            return None;
        }
        Some(if parent == "/" {
            format!("/{name}")
        } else {
            format!("{parent}/{name}")
        })
    }

    fn ino_of(&mut self, path: &str) -> u64 {
        if let Some(&ino) = self.path_to_ino.get(path) {
            return ino;
        }
        let ino = self.next_ino;
        self.next_ino += 1;
        self.path_to_ino.insert(path.to_string(), ino);
        self.ino_to_path.insert(ino, path.to_string());
        ino
    }

    fn attr_for(&mut self, path: &str, ino: u64) -> Option<FileAttr> {
        let e = self.fs.lookup(path).ok()?;
        let kind = if e.is_dir() {
            FileType::Directory
        } else {
            FileType::RegularFile
        };
        let now = SystemTime::now();
        Some(FileAttr {
            ino,
            size: e.size,
            blocks: e.size.div_ceil(512),
            atime: now,
            mtime: now,
            ctime: now,
            crtime: now,
            kind,
            perm: if e.is_dir() { 0o755 } else { 0o644 },
            nlink: if e.is_dir() { 2 } else { 1 },
            uid: 0,
            gid: 0,
            rdev: 0,
            blksize: 512,
            flags: 0,
        })
    }
}

impl Filesystem for FuseFs {
    fn lookup(&mut self, _req: &Request, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let Some(parent_path) = self.path_of(parent).map(|s| s.to_string()) else {
            reply.error(libc::ENOENT);
            return;
        };
        let Some(path) = Self::join(&parent_path, name) else {
            reply.error(libc::EINVAL);
            return;
        };
        match self.fs.lookup(&path) {
            Ok(_) => {
                let ino = self.ino_of(&path);
                match self.attr_for(&path, ino) {
                    Some(attr) => reply.entry(&std::time::Duration::from_secs(60), &attr, 0),
                    None => reply.error(libc::ENOENT),
                }
            }
            Err(_) => reply.error(libc::ENOENT),
        }
    }

    fn getattr(&mut self, _req: &Request, ino: u64, _fh: Option<u64>, reply: fuser::ReplyAttr) {
        let Some(path) = self.path_of(ino).map(|s| s.to_string()) else {
            reply.error(libc::ENOENT);
            return;
        };
        match self.attr_for(&path, ino) {
            Some(attr) => reply.attr(&std::time::Duration::from_secs(60), &attr),
            None => reply.error(libc::ENOENT),
        }
    }

    fn read(
        &mut self,
        _req: &Request,
        ino: u64,
        _fh: u64,
        offset: i64,
        size: u32,
        _flags: i32,
        _lock: Option<u64>,
        reply: ReplyData,
    ) {
        let Some(path) = self.path_of(ino).map(|s| s.to_string()) else {
            reply.error(libc::ENOENT);
            return;
        };
        let mut buf = vec![0u8; size as usize];
        match self.fs.read_file(&path, offset as u64, &mut buf) {
            Ok(n) => reply.data(&buf[..n]),
            Err(_) => reply.error(libc::EIO),
        }
    }

    fn write(
        &mut self,
        _req: &Request,
        ino: u64,
        _fh: u64,
        offset: i64,
        data: &[u8],
        _write_flags: u32,
        _flags: i32,
        _lock: Option<u64>,
        reply: ReplyWrite,
    ) {
        let Some(path) = self.path_of(ino).map(|s| s.to_string()) else {
            reply.error(libc::ENOENT);
            return;
        };
        match self.fs.write_at(&path, offset as u64, data) {
            Ok(n) => reply.written(n as u32),
            Err(_) => reply.error(libc::EIO),
        }
    }

    fn readdir(
        &mut self,
        _req: &Request,
        ino: u64,
        _fh: u64,
        offset: i64,
        mut reply: ReplyDirectory,
    ) {
        let Some(path) = self.path_of(ino).map(|s| s.to_string()) else {
            reply.error(libc::ENOENT);
            return;
        };
        match self.fs.read_dir(&path) {
            Ok(entries) => {
                for (i, e) in entries.iter().enumerate().skip(offset as usize) {
                    let kind = if e.is_dir() {
                        FileType::Directory
                    } else {
                        FileType::RegularFile
                    };
                    let child_path =
                        Self::join(&path, OsStr::new(&e.name)).unwrap_or(e.name.clone());
                    let child_ino = self.ino_of(&child_path);
                    if reply.add(child_ino, (i + 1) as i64, kind, &e.name) {
                        break;
                    }
                }
                reply.ok();
            }
            Err(_) => reply.error(libc::EIO),
        }
    }

    fn mkdir(
        &mut self,
        _req: &Request,
        parent: u64,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        reply: ReplyEntry,
    ) {
        let Some(parent_path) = self.path_of(parent).map(|s| s.to_string()) else {
            reply.error(libc::ENOENT);
            return;
        };
        let Some(path) = Self::join(&parent_path, name) else {
            reply.error(libc::EINVAL);
            return;
        };
        match self.fs.mkdir(&path) {
            Ok(()) => {
                let ino = self.ino_of(&path);
                match self.attr_for(&path, ino) {
                    Some(attr) => reply.entry(&std::time::Duration::from_secs(60), &attr, 0),
                    None => reply.error(libc::EIO),
                }
            }
            Err(_) => reply.error(libc::EIO),
        }
    }

    fn create(
        &mut self,
        _req: &Request,
        parent: u64,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _flags: i32,
        reply: ReplyCreate,
    ) {
        let Some(parent_path) = self.path_of(parent).map(|s| s.to_string()) else {
            reply.error(libc::ENOENT);
            return;
        };
        let Some(path) = Self::join(&parent_path, name) else {
            reply.error(libc::EINVAL);
            return;
        };
        match self.fs.create(&path, 0x20) {
            Ok(_) => {
                let ino = self.ino_of(&path);
                match self.attr_for(&path, ino) {
                    Some(attr) => {
                        reply.created(&std::time::Duration::from_secs(60), &attr, 0, 0, 0)
                    }
                    None => reply.error(libc::EIO),
                }
            }
            Err(_) => reply.error(libc::EIO),
        }
    }

    fn unlink(&mut self, _req: &Request, parent: u64, name: &OsStr, reply: fuser::ReplyEmpty) {
        let Some(parent_path) = self.path_of(parent).map(|s| s.to_string()) else {
            reply.error(libc::ENOENT);
            return;
        };
        let Some(path) = Self::join(&parent_path, name) else {
            reply.error(libc::EINVAL);
            return;
        };
        match self.fs.unlink(&path) {
            Ok(()) => reply.ok(),
            Err(_) => reply.error(libc::EIO),
        }
    }

    fn rmdir(&mut self, req: &Request, parent: u64, name: &OsStr, reply: fuser::ReplyEmpty) {
        self.unlink(req, parent, name, reply)
    }

    fn open(&mut self, _req: &Request, ino: u64, _flags: i32, reply: ReplyOpen) {
        if self.path_of(ino).is_some() {
            reply.opened(0, 0);
        } else {
            reply.error(libc::ENOENT);
        }
    }

    fn flush(
        &mut self,
        _req: &Request,
        _ino: u64,
        _fh: u64,
        _lock_owner: u64,
        reply: fuser::ReplyEmpty,
    ) {
        let _ = self.fs.flush();
        reply.ok();
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("moos-fs: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<(), String> {
    match &cli.cmd {
        Cmd::Mount { img, mnt } => {
            let dev = ImgFile::open(img).map_err(|e| format!("{e}"))?;
            let fs = fs::mount(dev).map_err(|e| format!("{e}"))?;
            let fuse = FuseFs::new(fs);
            fuser::mount2(
                fuse,
                mnt,
                &[MountOption::RW, MountOption::FSName("moos-fs".to_string())],
            )
            .map_err(|e| format!("mount {} at {} failed: {e}", img.display(), mnt.display()))
        }
        Cmd::Mkfs { img, size_mib } => {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(img)
                .map_err(|e| e.to_string())?;
            file.set_len(*size_mib as u64 * 1024 * 1024)
                .map_err(|e| e.to_string())?;
            let mut dev = ImgFile {
                file,
                sectors: *size_mib as u64 * 2048,
            };
            mkfs(&mut dev, sectors_for_mib(*size_mib), b"MOOSK   FS ")
                .map_err(|e| format!("{e}"))?;
            Ok(())
        }
        Cmd::Write { img, path, text } => {
            let mut fs = fs::mount(ImgFile::open(img).map_err(|e| format!("{e}"))?)
                .map_err(|e| format!("{e}"))?;
            let mut h = fs.open(path, true, 0x20).map_err(|e| format!("{e}"))?;
            fs.truncate_handle(&mut h, 0)
                .map_err(|e| format!("{e}"))?;
            fs.write_handle(&mut h, 0, text.as_bytes())
                .map_err(|e| format!("{e}"))?;
            fs.close_handle(h).map_err(|e| format!("{e}"))?;
            fs.flush().map_err(|e| format!("{e}"))
        }
        Cmd::Truncate { img, path, size } => {
            let mut fs = fs::mount(ImgFile::open(img).map_err(|e| format!("{e}"))?)
                .map_err(|e| format!("{e}"))?;
            let mut h = fs.open(path, false, 0x20).map_err(|e| format!("{e}"))?;
            fs.truncate_handle(&mut h, *size)
                .map_err(|e| format!("{e}"))?;
            fs.close_handle(h).map_err(|e| format!("{e}"))?;
            fs.flush().map_err(|e| format!("{e}"))
        }
        Cmd::Mkdir { img, path } => {
            let mut fs = fs::mount(ImgFile::open(img).map_err(|e| format!("{e}"))?)
                .map_err(|e| format!("{e}"))?;
            fs.mkdir(path).map_err(|e| format!("{e}"))?;
            fs.flush().map_err(|e| format!("{e}"))
        }
        Cmd::Ls { img, path } => {
            let mut fs = fs::mount(ImgFile::open(img).map_err(|e| format!("{e}"))?)
                .map_err(|e| format!("{e}"))?;
            for e in fs.read_dir(path).map_err(|e| format!("{e}"))? {
                println!(
                    "{} {} {}",
                    if e.is_dir() { 'd' } else { '-' },
                    e.size,
                    e.name
                );
            }
            Ok(())
        }
        Cmd::Cat { img, path } => {
            let mut fs = fs::mount(ImgFile::open(img).map_err(|e| format!("{e}"))?)
                .map_err(|e| format!("{e}"))?;
            // stream in chunks: entry.size is an on-disk u64 and may be garbage
            const CHUNK: usize = 64 * 1024;
            let mut off = 0u64;
            let mut buf = vec![0u8; CHUNK];
            loop {
                let n = fs
                    .read_file(path, off, &mut buf)
                    .map_err(|e| format!("{e}"))?;
                if n == 0 {
                    break;
                }
                std::io::stdout()
                    .write_all(&buf[..n])
                    .map_err(|e| e.to_string())?;
                off += n as u64;
            }
            Ok(())
        }
        Cmd::Rm { img, path } => {
            let mut fs = fs::mount(ImgFile::open(img).map_err(|e| format!("{e}"))?)
                .map_err(|e| format!("{e}"))?;
            fs.unlink(path).map_err(|e| format!("{e}"))?;
            fs.flush().map_err(|e| format!("{e}"))
        }
        Cmd::MkfsFat16 { img, size_mib } => {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(img)
                .map_err(|e| e.to_string())?;
            file.set_len(*size_mib as u64 * 1024 * 1024)
                .map_err(|e| e.to_string())?;
            let mut dev = ImgFile {
                file,
                sectors: *size_mib as u64 * 2048,
            };
            fat16::mkfs(&mut dev, sectors_for_mib(*size_mib), b"MOOSK   FS ")
                .map_err(|e| format!("{e}"))?;
            Ok(())
        }
        Cmd::MkfsExt2 { img } => {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(img)
                .map_err(|e| e.to_string())?;
            file.set_len(4 * 1024 * 1024).map_err(|e| e.to_string())?;
            let mut dev = ImgFile {
                file,
                sectors: 4 * 2048,
            };
            ext2::mkfs(&mut dev).map_err(|e| format!("{e}"))
        }
        Cmd::MkfsIso9660 { img, src, size_mib } => {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(img)
                .map_err(|e| e.to_string())?;
            file.set_len(*size_mib as u64 * 1024 * 1024)
                .map_err(|e| e.to_string())?;
            let mut dev = ImgFile {
                file,
                sectors: *size_mib as u64 * 2048,
            };
            let mut files = Vec::new();
            collect_files(src, src, &mut files).map_err(|e| e.to_string())?;
            let entries: Vec<iso9660::MkEntry> = files
                .iter()
                .map(|(p, d)| iso9660::MkEntry { path: p, data: d })
                .collect();
            iso9660::mkfs(&mut dev, "MOOSK ISO9660", &entries).map_err(|e| format!("{e}"))
        }
    }
}

/// Recursively collect `dir` under `base` as ('/'-separated rel path, bytes).
fn collect_files(
    dir: &Path,
    base: &Path,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), std::io::Error> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let rel = p
            .strip_prefix(base)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let rel = format!("/{}", rel.to_string_lossy().replace('\\', "/"));
        if p.is_dir() {
            collect_files(&p, base, out)?;
        } else {
            out.push((rel, std::fs::read(&p)?));
        }
    }
    Ok(())
}

#[cfg(test)]
mod lit {
    //! Drive the lit/FileCheck suites under tests/fat32 + tests/fat16 +
    //! tests/ext2 + tests/iso9660 from `cargo test` (all lit tests of the
    //! repo live in the root tests/ dir; each Rust crate has this one
    //! #[test] driver pointing at its areas).
    use std::path::PathBuf;
    use std::process::Command;

    #[test]
    fn lit_filecheck_suite() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let tests_dir = manifest.parent().unwrap().parent().unwrap().join("tests");
        let lit_dirs = [
            tests_dir.join("fat32"),
            tests_dir.join("fat16"),
            tests_dir.join("ext2"),
            tests_dir.join("iso9660"),
        ];

        let llvm_dir = std::env::var("MOOS_LLVM_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                manifest
                    .parent()
                    .unwrap()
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
            .args(&lit_dirs)
            .env(
                "FAT32_BIN",
                std::env::var("CARGO_BIN_EXE_moos-fs").unwrap_or_else(|_| {
                    manifest
                        .parent()
                        .unwrap()
                        .parent()
                        .unwrap()
                        .join("build/host/fs/debug/moos-fs")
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
