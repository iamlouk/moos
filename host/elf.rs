//! ELF loader: copies the aarch64 kernel image into the emulated RAM window at
//! `ram_base` and applies the static relocations `--emit-relocs` keeps (code is
//! PC-relative; data pointers are ABS64/ABS32 and get the load delta).
//! Runtime address = link address + delta, delta = ram_base - ram_link_base.

use std::ffi::c_void;

use crate::dtb::Machine;

extern "C" {
    fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
}

const PROT_READ: i32 = 1;
const PROT_EXEC: i32 = 4;

/// Host page size (macOS arm64) — W^X mprotect granularity.
const PAGE_SIZE: u64 = 0x4000;

const EM_AARCH64: u16 = 183;
const ET_EXEC: u16 = 2;
const PT_LOAD: u32 = 1;
const PF_X: u32 = 1;
const SHT_RELA: u32 = 4;
const R_AARCH64_ABS64: u32 = 257;
const R_AARCH64_ABS32: u32 = 258;

/// Elf64_Ehdr is 64 bytes; Shdr/Phdr/Sym/Rela entries are all read at fixed
/// offsets inside their table entry.
const EHDR_SIZE: usize = 64;
const ENTRY_SIZE: usize = 24;
/// Field offsets used below (Elf64 layout, gABI).
const E_MACHINE: usize = 18;
const E_TYPE: usize = 16;
const E_PHOFF: usize = 0x20;
const E_SHOFF: usize = 0x28;
const E_PHENTSIZE: usize = 0x36;
const E_PHNUM: usize = 0x38;
const E_SHENTSIZE: usize = 0x3a;
const E_SHNUM: usize = 0x3c;
const E_SHSTRNDX: usize = 0x3e;
const PH_TYPE: usize = 0;
const PH_FLAGS: usize = 4;
const PH_OFFSET: usize = 0x08;
const PH_VADDR: usize = 0x10;
const PH_FILESZ: usize = 0x20;
const PH_MEMSZ: usize = 0x28;
const SH_NAME: usize = 0;
const SH_TYPE: usize = 4;
const SH_OFFSET: usize = 0x18;
const SH_SIZE: usize = 0x20;
const SH_LINK: usize = 0x28;

fn rd16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn rd64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// A validated ELF64 image: every table is known to lie inside `b`.
struct Elf<'a> {
    b: &'a [u8],
    phoff: usize,
    phentsize: usize,
    phnum: usize,
    shoff: usize,
    shentsize: usize,
    shnum: usize,
    shstrndx: usize,
}

impl<'a> Elf<'a> {
    fn parse(b: &'a [u8]) -> Result<Elf<'a>, String> {
        if b.len() < EHDR_SIZE || &b[0..4] != b"\x7fELF" || b[4] != 2 || b[5] != 1 {
            return Err("not a little-endian ELF64".into());
        }
        if rd16(b, E_MACHINE) != EM_AARCH64 {
            return Err("not an aarch64 ELF".into());
        }
        if rd16(b, E_TYPE) != ET_EXEC {
            return Err("not an ET_EXEC kernel image".into());
        }
        let e = Elf {
            b,
            phoff: rd64(b, E_PHOFF) as usize,
            phentsize: rd16(b, E_PHENTSIZE) as usize,
            phnum: rd16(b, E_PHNUM) as usize,
            shoff: rd64(b, E_SHOFF) as usize,
            shentsize: rd16(b, E_SHENTSIZE) as usize,
            shnum: rd16(b, E_SHNUM) as usize,
            shstrndx: rd16(b, E_SHSTRNDX) as usize,
        };
        e.check_table(e.phoff, e.phentsize, e.phnum, "phdr")?;
        e.check_table(e.shoff, e.shentsize, e.shnum, "shdr")?;
        if e.shnum > 0 && e.shstrndx >= e.shnum {
            return Err("bad shstrndx".into());
        }
        Ok(e)
    }

    fn check_table(&self, off: usize, entsize: usize, n: usize, what: &str) -> Result<(), String> {
        let end = off
            .checked_add(n.checked_mul(entsize).ok_or("table size overflow")?)
            .ok_or("table offset overflow")?;
        if n > 0 && (entsize < ENTRY_SIZE || end > self.b.len()) {
            return Err(format!("{} table out of bounds", what));
        }
        Ok(())
    }

    fn phdr(&self, i: usize) -> &'a [u8] {
        self.slice(self.phoff + i * self.phentsize)
    }

    fn shdr(&self, i: usize) -> &'a [u8] {
        self.slice(self.shoff + i * self.shentsize)
    }

    fn slice(&self, at: usize) -> &'a [u8] {
        &self.b[at..]
    }

    fn sh_name(&self, i: usize) -> &'a str {
        self.cstr(self.shstr_off() + rd32(self.shdr(i), SH_NAME) as usize)
    }

    fn shstr_off(&self) -> usize {
        rd64(self.shdr(self.shstrndx), SH_OFFSET) as usize
    }

    /// NUL-terminated string at `at` (empty when out of range).
    fn cstr(&self, at: usize) -> &'a str {
        let tail = self.b.get(at..).unwrap_or(&[]);
        let end = tail.iter().position(|&c| c == 0).unwrap_or(tail.len());
        std::str::from_utf8(&tail[..end]).unwrap_or("")
    }

    fn find_section(&self, name: &str) -> Option<usize> {
        (0..self.shnum).find(|&i| self.sh_name(i) == name)
    }

    /// Symbol `name`'s link-time value, from .symtab (+ its linked strtab).
    fn symbol(&self, name: &str) -> Option<u64> {
        let i = self.find_section(".symtab")?;
        let sh = self.shdr(i);
        // sh_link names the strtab section: an out-of-range index would make
        // shdr() index past the table
        let strndx = rd32(sh, SH_LINK) as usize;
        if strndx >= self.shnum {
            return None;
        }
        let strtab = rd64(self.shdr(strndx), SH_OFFSET) as usize;
        let size = rd64(sh, SH_SIZE) as usize;
        let data = self.b.get(rd64(sh, SH_OFFSET) as usize..)?.get(..size)?;
        data.as_chunks::<ENTRY_SIZE>()
            .0
            .iter()
            .find(|sym| {
                let sym = *sym;
                let st_name = rd32(&sym[..], 0) as usize;
                self.cstr(strtab + st_name) == name
            })
            .map(|sym| rd64(&sym[..], 8))
    }
}

/// Where the image landed in the emulated RAM.
pub struct Loaded {
    /// Runtime address of `_entry`.
    pub entry: u64,
    /// Runtime address of the lowest loaded byte (the DTB must stay below it).
    pub image_start: u64,
}

/// A parsed kernel image, loaded at the emulated RAM base.
pub struct Kernel<'a> {
    elf: Elf<'a>,
    m: &'a Machine,
    delta: u64,
}

impl<'a> Kernel<'a> {
    pub fn open(bytes: &'a [u8], m: &'a Machine) -> Result<Kernel<'a>, String> {
        let elf = Elf::parse(bytes)?;
        let delta = m.ram_base.wrapping_sub(m.ram_link_base);
        Ok(Kernel { elf, m, delta })
    }

    /// Runtime address of symbol `name` (link value + load delta).
    pub fn addr(&self, name: &str) -> Option<u64> {
        self.elf.symbol(name).map(|v| v.wrapping_add(self.delta))
    }

    /// Copy the PT_LOAD segments into the emulated RAM, relocate and make the
    /// text segments executable.
    pub fn load(&self) -> Result<Loaded, String> {
        let e = &self.elf;
        let m = self.m;
        let mut text: Vec<(u64, u64)> = Vec::new();
        let mut lowest = u64::MAX;
        for i in 0..e.phnum {
            let ph = e.phdr(i);
            if rd32(ph, PH_TYPE) != PT_LOAD {
                continue;
            }
            let (off, filesz, memsz) = (
                rd64(ph, PH_OFFSET) as usize,
                rd64(ph, PH_FILESZ) as usize,
                rd64(ph, PH_MEMSZ) as usize,
            );
            let vaddr = rd64(ph, PH_VADDR);
            let dst = vaddr.wrapping_add(self.delta);
            if filesz > memsz {
                return Err(format!("segment {vaddr:#x}: filesz > memsz"));
            }
            if off.checked_add(filesz).is_none_or(|end| end > e.b.len()) {
                return Err(format!("segment {vaddr:#x}: file range out of bounds"));
            }
            if dst < m.ram_base || dst.saturating_add(memsz as u64) > m.ram_base + m.ram_size {
                return Err(format!("segment {vaddr:#x} outside the emulated RAM"));
            }
            unsafe {
                std::ptr::copy_nonoverlapping(e.b.as_ptr().add(off), dst as *mut u8, filesz);
                std::ptr::write_bytes((dst as *mut u8).add(filesz), 0, memsz - filesz);
            }
            lowest = lowest.min(dst);
            if rd32(ph, PH_FLAGS) & PF_X != 0 {
                text.push((dst, memsz as u64));
            }
        }
        if lowest == u64::MAX {
            return Err("no PT_LOAD segment".into());
        }
        self.relocate()?;
        for (base, len) in text {
            let start = base & !(PAGE_SIZE - 1);
            let end = (base + len).div_ceil(PAGE_SIZE) * PAGE_SIZE;
            let rc = unsafe {
                mprotect(
                    start as *mut c_void,
                    (end - start) as usize,
                    PROT_READ | PROT_EXEC,
                )
            };
            if rc != 0 {
                return Err(format!("mprotect {start:#x}+{:#x} failed", end - start));
            }
        }
        let entry = e
            .symbol("_entry")
            .ok_or_else(|| "no _entry symbol".to_string())?;
        Ok(Loaded {
            entry: entry.wrapping_add(self.delta),
            image_start: lowest,
        })
    }

    /// Add the load delta to every absolute relocation inside the image. The
    /// stored value is already resolved by lld --emit-relocs, so the delta is
    /// all that is missing; PC-relative relocs need nothing (both sides move).
    fn relocate(&self) -> Result<(), String> {
        let e = &self.elf;
        let m = self.m;
        let delta = self.delta;
        for i in 0..e.shnum {
            if rd32(e.shdr(i), SH_TYPE) != SHT_RELA || !e.sh_name(i).starts_with(".rela") {
                continue;
            }
            let sh = e.shdr(i);
            let size = rd64(sh, SH_SIZE) as usize;
            let Some(data) = e
                .b
                .get(rd64(sh, SH_OFFSET) as usize..)
                .and_then(|d| d.get(..size))
            else {
                return Err(format!(".rela section {} out of bounds", e.sh_name(i)));
            };
            for r in data.as_chunks::<ENTRY_SIZE>().0 {
                let r = &r[..];
                let offset = rd64(r, 0);
                // skip what lands outside the loaded image
                if offset < m.ram_link_base || offset + 8 > m.ram_link_base + m.ram_size {
                    continue;
                }
                let addr = offset.wrapping_add(delta) as *mut u8;
                match rd32(r, 8) {
                    R_AARCH64_ABS64 => unsafe {
                        let cur = std::ptr::read_unaligned(addr as *const u64);
                        std::ptr::write_unaligned(addr as *mut u64, cur.wrapping_add(delta));
                    },
                    R_AARCH64_ABS32 => unsafe {
                        let cur = std::ptr::read_unaligned(addr as *const u32);
                        std::ptr::write_unaligned(addr as *mut u32, cur.wrapping_add(delta as u32));
                    },
                    _ => {}
                }
            }
        }
        Ok(())
    }
}
