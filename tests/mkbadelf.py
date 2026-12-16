#!/usr/bin/env python3
"""Write deliberately malformed ELF64 files into <outdir> for the
negative loader lit test (tests/kernel/elf-bad.test). Each file trips exactly
one loader check and must be rejected with MOOSK_ENOEXEC (-8).

User images are position independent: ET_DYN (PIE) linked at base 0, so the
fixtures are ET_DYN too — a fixed-address image is rejected on its own
(bad-etexec) and would mask every other check.
"""
import os
import struct
import sys

EM = {"rv64": 243, "x86_64": 62, "arm64": 183}

EHDR = struct.Struct("<16sHHIQQQIHHHHHH")
PHDR = struct.Struct("<IIQQQQQQ")
ET_EXEC, ET_DYN = 2, 3
PT_LOAD = 1


def elf(name, outdir, machine, phdrs, e_type=ET_DYN, entry=0):
    e_ident = b"\x7fELF" + bytes([2, 1, 1]) + bytes(9)  # ELF64, LE, v1
    eh = EHDR.pack(e_ident, e_type, machine, 1, entry, 64, 0, 0, 64, 56,
                   len(phdrs), 0, 0, 0)
    blob = eh + b"".join(PHDR.pack(*p) for p in phdrs) + bytes(8192)
    with open(os.path.join(outdir, name), "wb") as f:
        f.write(blob)


def seg(vaddr, filesz=0x10, memsz=0x1000, offset=None):
    """One PT_LOAD; offset follows vaddr in-page unless overridden."""
    return (PT_LOAD, 5, 0 if offset is None else offset, vaddr, vaddr,
            filesz, memsz, 0x1000)


def main():
    if len(sys.argv) != 3:
        sys.exit("mkbadelf.py: need <outdir> <arch> (arch: {})".format(
            ", ".join(sorted(EM))))
    outdir, arch = sys.argv[1], sys.argv[2]
    if arch not in EM:
        sys.exit("mkbadelf.py: unknown arch '{}' (known: {})".format(
            arch, ", ".join(sorted(EM))))
    em = EM[arch]
    os.makedirs(outdir, exist_ok=True)
    elf("bad-magic", outdir, em, [seg(0)])  # patched below
    with open(os.path.join(outdir, "bad-magic"), "r+b") as f:
        f.write(b"\x7fELX")
    elf("bad-machine", outdir, em + 1, [seg(0)])
    elf("bad-phnum", outdir, em, [seg(0)])  # patched below
    with open(os.path.join(outdir, "bad-phnum"), "r+b") as f:
        f.seek(56)  # e_phnum offset in ehdr
        f.write(struct.pack("<H", 0))
    # fixed-address image: ET_EXEC at the bare-metal user window base
    elf("bad-etexec", outdir, em, [seg(0x50000000)], e_type=ET_EXEC,
        entry=0x50000000)
    # ET_DYN but linked at a non-zero base
    elf("bad-base", outdir, em, [seg(0x1000)])
    # segment with p_memsz wrapping the address space (window check)
    elf("bad-memsz", outdir, em, [seg(0, memsz=0xFFFFFFFFFFFF0000)])
    # second segment outside the user window (the first keeps base 0 valid)
    elf("bad-vaddr-high", outdir, em, [seg(0), seg(0x80000000)])
    # second segment whose file and vaddr offsets differ in-page
    elf("bad-offset", outdir, em, [seg(0), seg(0x3000, offset=0x200)])
    # p_filesz > p_memsz
    elf("bad-filesz", outdir, em, [seg(0, filesz=0x2000, memsz=0x1000)])
    # no loadable segment at all
    elf("bad-noload", outdir, em, [(0x6474E551,) + (6,) * 7])  # PT_GNU_STACK


if __name__ == "__main__":
    main()
