//! hosted.rs — Rust side of the hosted moosk core: the extern "C" bindings to
//! the kernel/arch/host archive (hand-written FFI for the small host-core
//! API; the surface is tiny and stable, so no bindgen run is needed), the
//! special device-tree blob the runner builds for the hosted boot, and the
//! guest run/exit machinery.

use std::ffi::{c_char, c_long, c_void};

extern "C" {
    fn moos_host_boot(dtb: *const c_void, dtb_len: usize) -> i32;
    fn moos_host_syscall(nr: c_long, a0: c_long, a1: c_long, a2: c_long, a3: c_long) -> c_long;
    fn moos_host_set_run_task(fn_: HostRunTaskFn, arg: *mut c_void);
    fn moos_host_call_guest(entry: u64, argc: u64, argv: u64) -> !;
    fn moos_host_run_elf(
        path: *const c_char,
        path_len: usize,
        argc: i32,
        argv: *const *const c_char,
        argv_lens: *const usize,
    ) -> c_long;
    fn moos_host_mount_hostfs(
        host_dir: *const c_char,
        host_dir_len: usize,
        mnt: *const c_char,
        mnt_len: usize,
    ) -> i32;
    fn moos_host_load_delta() -> u64;
}

/// Callback type matching `moos_host_run_task_fn` in host-core.hh.
pub type HostRunTaskFn =
    extern "C" fn(entry: u64, argc: u64, argv: u64, arg: *mut c_void) -> c_long;

/// moosk syscall numbers (lib/moosk/moosk/syscall.hh).
pub const SYS_WRITE: c_long = 1;
pub const SYS_EXIT: c_long = 2;
pub const SYS_READ: c_long = 3;
pub const SYS_OPEN: c_long = 4;
pub const SYS_CLOSE: c_long = 5;
pub const SYS_MKDIR: c_long = 6;
pub const SYS_STAT: c_long = 11;
pub const SYS_SEEK: c_long = 28;
pub const SYS_READDIR: c_long = 29;

pub const O_RDONLY: c_long = 0;
pub const O_WRONLY: c_long = 1;
pub const O_RDWR: c_long = 2;
pub const O_CREAT: c_long = 0o100;
pub const O_DIRECTORY: c_long = 0o200000;

/// lseek whence values (same numbers as linux SEEK_* / WASI).
pub const SEEK_SET: c_long = 0;
pub const SEEK_CUR: c_long = 1;
pub const SEEK_END: c_long = 2;

pub const SYS_MMAP: c_long = 7;
pub const PROT_READ: c_long = 0x1;
pub const PROT_WRITE: c_long = 0x2;
pub const MAP_ANON: c_long = 0x20;

/// Dispatch a syscall through the hosted kernel (same entry the guest shim
/// uses).
pub fn syscall(nr: c_long, a0: c_long, a1: c_long, a2: c_long, a3: c_long) -> c_long {
    unsafe { moos_host_syscall(nr, a0, a1, a2, a3) }
}

/// One page inside the user VA window, mmap'd through the hosted syscall
/// layer on first use: the kernel's trust boundary only accepts pointer
/// args inside the window, so runner-driven syscalls stage through here.
fn scratch_page() -> *mut u8 {
    static SCRATCH: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let addr = *SCRATCH.get_or_init(|| {
        let a = syscall(SYS_MMAP, 0, 16384, PROT_READ | PROT_WRITE, MAP_ANON);
        assert!(a > 0, "hosted scratch mmap failed: {}", a);
        a as usize
    });
    addr as *mut u8
}

/// Copy buf into the window scratch page at byte offset `off` and return
/// (ptr, len) for syscall args. off + buf.len() must be <= one page.
pub fn stage_at(buf: &[u8], off: usize) -> (*mut u8, usize) {
    assert!(off + buf.len() <= 16384);
    let p = unsafe { scratch_page().add(off) };
    unsafe { std::ptr::copy_nonoverlapping(buf.as_ptr(), p, buf.len()) };
    (p, buf.len())
}

/// Stage at offset 0 (the common case).
pub fn stage(buf: &[u8]) -> (*mut u8, usize) {
    stage_at(buf, 0)
}

/// Write to a hosted fd from Rust (driver-level use of the syscall layer).
pub fn write(fd: c_long, buf: &[u8]) -> c_long {
    let (p, len) = stage(buf);
    syscall(SYS_WRITE, fd, p as c_long, len as c_long, 0)
}

// ---- special DTB for the hosted boot ----

const FDT_MAGIC: u32 = 0xd00dfeed;
const FDT_BEGIN_NODE: u32 = 1;
const FDT_END_NODE: u32 = 2;
const FDT_PROP: u32 = 3;
const FDT_END: u32 = 9;

/// Minimal FDT builder (big-endian), just enough for the hosted core:
/// root { model, compatible; chosen { bootargs? }; memory { reg }; cpus {
/// cpu@0 { device_type, reg } } }. The kernel's dtb parser is in-place and
/// needs only the standard header + struct/strings blocks.
pub struct DtbBuilder {
    strings: Vec<u8>,
    string_off: Vec<(String, u32)>,
    strukt: Vec<u8>,
}

impl Default for DtbBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl DtbBuilder {
    pub fn new() -> Self {
        DtbBuilder {
            strings: Vec::new(),
            string_off: Vec::new(),
            strukt: Vec::new(),
        }
    }

    fn string_off(&mut self, s: &str) -> u32 {
        if let Some((_, off)) = self.string_off.iter().find(|(n, _)| n == s) {
            return *off;
        }
        let off = self.strings.len() as u32;
        self.strings.extend_from_slice(s.as_bytes());
        self.strings.push(0);
        self.string_off.push((s.to_string(), off));
        off
    }

    fn tok(&mut self, t: u32) {
        self.strukt.extend_from_slice(&t.to_be_bytes());
    }

    fn pad4(&mut self) {
        while !self.strukt.len().is_multiple_of(4) {
            self.strukt.push(0);
        }
    }

    pub fn begin_node(&mut self, name: &str) {
        self.tok(FDT_BEGIN_NODE);
        self.strukt.extend_from_slice(name.as_bytes());
        self.strukt.push(0);
        self.pad4();
    }

    pub fn end_node(&mut self) {
        self.tok(FDT_END_NODE);
    }

    pub fn prop(&mut self, name: &str, data: &[u8]) {
        let name_off = self.string_off(name);
        self.tok(FDT_PROP);
        self.strukt
            .extend_from_slice(&(data.len() as u32).to_be_bytes());
        self.strukt.extend_from_slice(&name_off.to_be_bytes());
        self.strukt.extend_from_slice(data);
        self.pad4();
    }

    pub fn prop_str(&mut self, name: &str, value: &str) {
        let mut v = value.as_bytes().to_vec();
        v.push(0);
        self.prop(name, &v);
    }

    pub fn prop_u32(&mut self, name: &str, v: u32) {
        self.prop(name, &v.to_be_bytes());
    }

    pub fn prop_u64(&mut self, name: &str, v: u64) {
        self.prop(name, &v.to_be_bytes());
    }

    pub fn prop_reg64(&mut self, name: &str, base: u64, size: u64) {
        let mut v = Vec::with_capacity(16);
        v.extend_from_slice(&base.to_be_bytes());
        v.extend_from_slice(&size.to_be_bytes());
        self.prop(name, &v);
    }

    /// Finish into a complete FDT blob.
    pub fn build(mut self, bootargs: Option<&str>) -> Vec<u8> {
        self.begin_node("");
        self.prop_str("model", "moos,host");
        self.prop_str("compatible", "moos,host");
        self.begin_node("chosen");
        if let Some(ba) = bootargs {
            self.prop_str("bootargs", ba);
        }
        self.end_node();
        self.begin_node("memory");
        self.prop_str("device_type", "memory");
        self.prop_reg64("reg", 0x1_0000_0000, 128 * 1024 * 1024);
        self.end_node();
        self.begin_node("cpus");
        self.prop_u32("#address-cells", 1);
        self.prop_u32("#size-cells", 0);
        self.begin_node("cpu@0");
        self.prop_str("device_type", "cpu");
        self.prop_u32("reg", 0);
        self.end_node();
        self.end_node();
        self.end_node();
        self.tok(FDT_END);

        let header_len = 40u32;
        let off_mem_rsv = header_len;
        let off_struct = off_mem_rsv + 16; // one empty reservation entry
        let off_strings = off_struct + self.strukt.len() as u32;
        let totalsize = off_strings + self.strings.len() as u32;

        let mut blob = Vec::with_capacity(totalsize as usize);
        let hdr: [u32; 10] = [
            FDT_MAGIC,
            totalsize,
            off_struct,
            off_strings,
            off_mem_rsv,
            17, // version
            16, // last_comp_version
            0,  // boot_cpuid
            self.strings.len() as u32,
            self.strukt.len() as u32,
        ];
        for f in hdr {
            blob.extend_from_slice(&f.to_be_bytes());
        }
        blob.extend_from_slice(&[0u8; 16]); // empty memory reservation map
        blob.extend_from_slice(&self.strukt);
        blob.extend_from_slice(&self.strings);
        blob
    }
}

/// Boot the hosted moosk core in-process with the special DTB.
pub fn boot(bootargs: Option<&str>) -> Result<(), crate::Error> {
    let dtb = DtbBuilder::new().build(bootargs);
    let rc = unsafe { moos_host_boot(dtb.as_ptr() as *const c_void, dtb.len()) };
    if rc != 0 {
        return Err(crate::Error::Host("hosted core boot failed".into()));
    }
    Ok(())
}

/// Mount a host directory into the hosted VFS (the 9p-share equivalent).
pub fn mount_hostfs(host_dir: &str, mnt: &str) -> Result<(), crate::Error> {
    let rc = unsafe {
        moos_host_mount_hostfs(
            host_dir.as_ptr() as *const c_char,
            host_dir.len(),
            mnt.as_ptr() as *const c_char,
            mnt.len(),
        )
    };
    if rc != 0 {
        return Err(crate::Error::Host(format!(
            "mount_hostfs {} at {} failed: {}",
            host_dir, mnt, rc
        )));
    }
    Ok(())
}

/// Address the guest's `moos_host_syscall_fn` slot is patched with, found in
/// the guest ELF's symtab by run_elf (user VAs are real host addresses in
/// the hosted core, so st_value is the runtime address).
static mut GUEST_FN_SLOT: u64 = 0;

/// Find a symbol's st_value in an ELF64 image's .symtab (little-endian).
fn elf64_sym(elf: &[u8], name: &str) -> Option<u64> {
    fn rd16(elf: &[u8], o: usize) -> usize {
        u16::from_le_bytes([elf[o], elf[o + 1]]) as usize
    }
    fn rd32(elf: &[u8], o: usize) -> usize {
        u32::from_le_bytes([elf[o], elf[o + 1], elf[o + 2], elf[o + 3]]) as usize
    }
    fn rd64(elf: &[u8], o: usize) -> u64 {
        u64::from_le_bytes(elf[o..o + 8].try_into().unwrap())
    }
    if elf.len() < 64 || &elf[0..4] != b"\x7fELF" || elf[4] != 2 {
        return None;
    }
    let shoff = rd64(elf, 0x28) as usize;
    let shentsize = rd16(elf, 0x3a);
    let shnum = rd16(elf, 0x3c);
    let shstrndx = rd16(elf, 0x3e);
    if shnum == 0 || shstrndx >= shnum {
        return None;
    }
    // section header string table
    let shstr = shoff + shstrndx * shentsize;
    let shstrtab = &elf[rd64(elf, shstr + 0x18) as usize..];
    let sec_name = |i: usize| -> &str {
        let h = shoff + i * shentsize;
        let noff = rd32(elf, h);
        let end = shstrtab[noff..]
            .iter()
            .position(|&c| c == 0)
            .map(|p| noff + p)
            .unwrap_or(shstrtab.len());
        std::str::from_utf8(&shstrtab[noff..end]).unwrap_or("")
    };
    for i in 0..shnum {
        let h = shoff + i * shentsize;
        if sec_name(i) != ".symtab" {
            continue;
        }
        let symoff = rd64(elf, h + 0x18) as usize;
        let symsize = rd64(elf, h + 0x20) as usize;
        let link = rd32(elf, h + 0x28); // strtab section index
        let sh = shoff + link * shentsize;
        let strtab = &elf[rd64(elf, sh + 0x18) as usize..];
        let mut o = symoff;
        while o + 24 <= symoff + symsize {
            let st_name = rd32(elf, o);
            let st_value = rd64(elf, o + 8);
            let end = strtab[st_name..]
                .iter()
                .position(|&c| c == 0)
                .map(|p| st_name + p)
                .unwrap_or(strtab.len());
            if &strtab[st_name..end] == name.as_bytes() {
                return Some(st_value);
            }
            o += 24;
        }
    }
    None
}

/// The run_task callback registered with the hosted core: patch the guest's
/// syscall trampoline slot, switch to the guest stack and call its entry
/// (the guest leaves via SYS_EXIT, which unwinds through the hosted
/// task-exit longjmp back into the core).
extern "C" fn run_guest_task(entry: u64, argc: u64, argv: u64, _arg: *mut c_void) -> c_long {
    unsafe {
        // the guest image is loaded at link-base + per-load delta, so its
        // trampoline slot sits at sym + delta (nested/duplicate guest
        // spawns each get their own delta)
        let slot = GUEST_FN_SLOT + moos_host_load_delta();
        assert!(slot != 0, "guest fn slot not patched by run_elf");
        let host_fn = moos_host_syscall as *const () as usize as u64;
        *(slot as *mut u64) = host_fn;
        moos_host_call_guest(entry, argc, argv)
    }
}

pub fn register_run_task() {
    unsafe { moos_host_set_run_task(run_guest_task, std::ptr::null_mut()) }
}

/// Name a negative MOOSK_E* return code for error messages (the values
/// mirror lib/moosk/moosk/moosk.hh, which are already negative).
fn errno_name(rc: c_long) -> &'static str {
    match -rc {
        1 => "EPERM",
        2 => "ENOENT",
        5 => "EIO",
        7 => "E2BIG",
        8 => "ENOEXEC",
        9 => "EBADF",
        12 => "ENOMEM",
        13 => "EACCES",
        17 => "EEXIST",
        21 => "EISDIR",
        22 => "EINVAL",
        24 => "EMFILE",
        28 => "ENOSPC",
        32 => "EPIPE",
        36 => "ENAMETOOLONG",
        38 => "ENOSYS",
        39 => "ENOTEMPTY",
        110 => "ETIMEDOUT",
        _ => "E?",
    }
}

/// The guest argv cap (host-core.cc moos_host_run_elf rejects more).
const GUEST_ARGV_MAX: usize = 32;

/// Load + run a moosk user ELF guest in-process; returns its exit code.
/// `path` is the moosk VFS path the hosted core loads from; `elf` are the
/// raw guest bytes (read by the caller from the host FS) used to find the
/// syscall trampoline slot in the symtab.
pub fn run_elf(path: &str, elf: &[u8], args: &[String]) -> Result<i32, crate::Error> {
    if args.len() > GUEST_ARGV_MAX {
        return Err(crate::Error::Host(format!(
            "{}: too many guest args ({} > {})",
            path,
            args.len(),
            GUEST_ARGV_MAX
        )));
    }
    // find the guest's syscall trampoline slot so run_guest_task can patch it
    let slot = elf64_sym(elf, "moos_host_syscall_fn")
        .ok_or_else(|| crate::Error::Host(format!("{}: no moos_host_syscall_fn symbol", path)))?;
    unsafe { GUEST_FN_SLOT = slot };
    let cargs: Vec<std::ffi::CString> = args
        .iter()
        .map(|a| std::ffi::CString::new(a.as_str()).unwrap())
        .collect();
    let ptrs: Vec<*const c_char> = cargs.iter().map(|c| c.as_ptr()).collect();
    let lens: Vec<usize> = args.iter().map(|a| a.len()).collect();
    let rc = unsafe {
        moos_host_run_elf(
            path.as_ptr() as *const c_char,
            path.len(),
            args.len() as i32,
            ptrs.as_ptr(),
            lens.as_ptr(),
        )
    };
    if rc < 0 && rc > -4096 {
        return Err(crate::Error::Host(format!(
            "run_elf {}: load failed: {} ({})",
            path,
            rc,
            errno_name(rc)
        )));
    }
    Ok(rc as i32)
}
