//! elf.rs — load the aarch64 moosk kernel ELF into the emulated RAM at a
//! host-mappable base. The kernel is linked at its QEMU base
//! (0x40200000, inside RAM at 0x40000000); macOS arm64 only allows MAP_FIXED
//! at >= 1 TiB, so the runner maps RAM at `ram_base` (1 TiB) and loads the
//! SAME binary at link_addr + delta, delta = ram_base - 0x40000000, applying
//! the static relocations kept by `--emit-relocs` (code is PC-relative and
//! needs none; data pointers are R_AARCH64_ABS64/32 and get +delta).

use std::ffi::c_void;

extern "C" {
    fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
}

const PROT_READ: i32 = 1;
const PROT_EXEC: i32 = 4;

const EM_AARCH64: u16 = 183;
const ET_EXEC: u16 = 2;
const PT_LOAD: u32 = 1;
const PF_X: u32 = 1;
const SHT_RELA: u32 = 4;
const R_AARCH64_ABS64: u32 = 257;
const R_AARCH64_ABS32: u32 = 258;

/// Kernel link base and the RAM window size (RAM starts at 0x40000000).
const KERNEL_LINK_BASE: u64 = 0x4000_0000;
const RAM_SIZE: u64 = 0x800_0000;

fn rd16(b: &[u8], o: usize) -> usize {
    u16::from_le_bytes([b[o], b[o + 1]]) as usize
}
fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn rd64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// Load `elf` into the RAM mapping at `ram_base` with load delta `delta`
/// (runtime addr = link addr + delta). Returns the runtime `_entry` address.
pub fn load(elf: &[u8], ram_base: u64, delta: u64) -> Result<u64, String> {
    if elf.len() < 64 || &elf[0..4] != b"\x7fELF" || elf[4] != 2 || elf[5] != 1 {
        return Err("not a little-endian ELF64".into());
    }
    if rd16(elf, 18) != EM_AARCH64 as usize {
        return Err("not an aarch64 ELF".into());
    }
    if rd16(elf, 16) != ET_EXEC as usize {
        return Err("not an ET_EXEC kernel image".into());
    }
    let phoff = rd64(elf, 0x20) as usize;
    let phentsize = rd16(elf, 0x36);
    let phnum = rd16(elf, 0x38);
    let shoff = rd64(elf, 0x28) as usize;
    let shentsize = rd16(elf, 0x3a);
    let shnum = rd16(elf, 0x3c);
    let shstrndx = rd16(elf, 0x3e);
    if phoff + phnum * phentsize > elf.len() || shoff + shnum * shentsize > elf.len() {
        return Err("phdr/shdr table out of bounds".into());
    }

    let ram = ram_base as *mut u8;

    // load PT_LOAD segments
    let mut text_ranges: Vec<(u64, u64)> = Vec::new(); // (addr, len) page-aligned later
    for i in 0..phnum {
        let h = phoff + i * phentsize;
        if rd32(elf, h) != PT_LOAD {
            continue;
        }
        let p_vaddr = rd64(elf, h + 0x10);
        let p_off = rd64(elf, h + 0x08) as usize;
        let p_filesz = rd64(elf, h + 0x20) as usize;
        let p_memsz = rd64(elf, h + 0x28) as usize;
        let p_flags = rd32(elf, h + 4);
        // runtime host address = link vaddr + delta (the RAM mapping sits at
        // ram_base, so link vaddr + delta lands inside it)
        let dst = (p_vaddr.wrapping_add(delta)) as *mut u8;
        unsafe {
            std::ptr::copy_nonoverlapping(elf.as_ptr().add(p_off), dst, p_filesz);
            std::ptr::write_bytes(dst.add(p_filesz), 0, p_memsz - p_filesz);
        }
        if p_flags & PF_X != 0 {
            text_ranges.push((p_vaddr, p_memsz as u64));
        }
    }
    let _ = ram;

    // apply static relocs from the --emit-relocs .rela.* sections
    if shnum > 0 && shstrndx < shnum {
        let shstr = shoff + shstrndx * shentsize;
        let shstrtab_off = rd64(elf, shstr + 0x18) as usize;
        let sec_name = |i: usize| -> String {
            let h = shoff + i * shentsize;
            let noff = rd32(elf, h) as usize;
            let start = shstrtab_off + noff;
            let end = elf[start..]
                .iter()
                .position(|&c| c == 0)
                .map(|p| start + p)
                .unwrap_or(elf.len());
            String::from_utf8_lossy(&elf[start..end]).into_owned()
        };
        for i in 0..shnum {
            let h = shoff + i * shentsize;
            if rd32(elf, h + 4) != SHT_RELA {
                continue;
            }
            if !sec_name(i).starts_with(".rela") {
                continue;
            }
            let symoff = rd64(elf, h + 0x18) as usize;
            let symsize = rd64(elf, h + 0x20) as usize;
            let mut o = symoff;
            while o + 24 <= symoff + symsize {
                let r_offset = rd64(elf, o);
                let r_info = rd64(elf, o + 8);
                let r_addend = rd64(elf, o + 16) as i64;
                let rtype = (r_info & 0xffff_ffff) as u32;
                // only fix up relocs that land inside the loaded image
                if !(KERNEL_LINK_BASE..KERNEL_LINK_BASE + RAM_SIZE).contains(&r_offset) {
                    o += 24;
                    continue;
                }
                let addr = (r_offset.wrapping_add(delta)) as *mut u8;
                match rtype {
                    // lld --emit-relocs leaves the RESOLVED link-time value in
                    // the section bytes and keeps only the original addend in
                    // r_addend, so the runtime fixup is the stored value plus
                    // the load delta — adding r_addend again would double-apply
                    // it (string-offset refs land mid-garbage, e.g. shell_cmd
                    // names read as unknown commands).
                    R_AARCH64_ABS64 => unsafe {
                        let cur = std::ptr::read_unaligned(addr as *const u64);
                        std::ptr::write_unaligned(addr as *mut u64, cur.wrapping_add(delta));
                    },
                    R_AARCH64_ABS32 => unsafe {
                        let cur = std::ptr::read_unaligned(addr as *const u32);
                        std::ptr::write_unaligned(
                            addr as *mut u32,
                            cur.wrapping_add(delta as u32),
                        );
                    },
                    _ => {
                        let _ = r_addend;
                    } // PC-relative (call/jump/adrp): both sides move by delta
                }
                o += 24;
            }
        }
    }

    // W^X: flip X segments from RW to R|X (host enforces it)
    for (vaddr, len) in text_ranges {
        let base = vaddr.wrapping_add(delta) & !0x3fffu64;
        let end = (vaddr.wrapping_add(delta) + len + 0x3fff) & !0x3fffu64;
        unsafe {
            mprotect(
                base as *mut c_void,
                (end - base) as usize,
                PROT_READ | PROT_EXEC,
            );
        }
    }

    // entry symbol
    let entry = sym(elf, shoff, shentsize, shnum, shstrndx, "_entry")
        .ok_or_else(|| "no _entry symbol".to_string())?;
    Ok(entry.wrapping_add(delta))
}

fn sym(
    elf: &[u8],
    shoff: usize,
    shentsize: usize,
    shnum: usize,
    shstrndx: usize,
    name: &str,
) -> Option<u64> {
    if shnum == 0 || shstrndx >= shnum {
        return None;
    }
    let shstr = shoff + shstrndx * shentsize;
    let shstrtab = rd64(elf, shstr + 0x18) as usize;
    let sec_name = |i: usize| -> &str {
        let h = shoff + i * shentsize;
        let noff = rd32(elf, h) as usize;
        let start = shstrtab + noff;
        let end = elf[start..]
            .iter()
            .position(|&c| c == 0)
            .map(|p| start + p)
            .unwrap_or(elf.len());
        std::str::from_utf8(&elf[start..end]).unwrap_or("")
    };
    for i in 0..shnum {
        let h = shoff + i * shentsize;
        if sec_name(i) != ".symtab" {
            continue;
        }
        let symoff = rd64(elf, h + 0x18) as usize;
        let symsize = rd64(elf, h + 0x20) as usize;
        let link = rd32(elf, h + 0x28) as usize;
        let sh = shoff + link * shentsize;
        let strtab = rd64(elf, sh + 0x18) as usize;
        let mut o = symoff;
        while o + 24 <= symoff + symsize {
            let st_name = rd32(elf, o) as usize;
            let st_value = rd64(elf, o + 8);
            let end = elf[strtab + st_name..]
                .iter()
                .position(|&c| c == 0)
                .map(|p| strtab + st_name + p)
                .unwrap_or(elf.len());
            if &elf[strtab + st_name..end] == name.as_bytes() {
                return Some(st_value);
            }
            o += 24;
        }
    }
    None
}
