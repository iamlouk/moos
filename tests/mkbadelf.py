#!/usr/bin/env python3
"""Write deliberately malformed ELF64 files into <outdir> for the
negative loader lit test (tests/kernel/elf-bad.test). Each file trips exactly
one loader check and must be rejected with MOOSK_ENOEXEC (-8)."""
import os
import struct
import sys

EM = {"rv64": 243, "x86_64": 62, "arm64": 183}

EHDR = struct.Struct("<16sHHIQQQIHHHHHH")
PHDR = struct.Struct("<IIQQQQQQ")


def elf(name, outdir, machine, phdrs):
    e_ident = b"\x7fELF" + bytes([2, 1, 1]) + bytes(9)  # ELF64, LE, v1
    eh = EHDR.pack(e_ident, 2, machine, 1, 0x50000000, 64, 0, 0, 64, 56,
                   len(phdrs), 0, 0, 0)
    blob = eh + b"".join(PHDR.pack(*p) for p in phdrs) + bytes(4096)
    with open(os.path.join(outdir, name), "wb") as f:
        f.write(blob)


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
    good_load = (1, 5, 0x200, 0x50000000, 0x50000000, 0x10, 0x1000, 0x1000)
    elf("bad-magic", outdir, em, [good_load])  # patched below
    with open(os.path.join(outdir, "bad-magic"), "r+b") as f:
        f.write(b"\x7fELX")
    elf("bad-machine", outdir, em + 1, [good_load])
    elf("bad-phnum", outdir, em, [good_load])  # patched below
    with open(os.path.join(outdir, "bad-phnum"), "r+b") as f:
        f.seek(56)  # e_phnum offset in ehdr
        f.write(struct.pack("<H", 0))
    # segment with p_memsz wrapping the address space (window check)
    elf("bad-memsz", outdir, em,
        [(1, 5, 0x200, 0x50000000, 0x50000000, 0x10, 0xFFFFFFFFFFFF0000, 0)])
    # segment below the user window
    elf("bad-vaddr", outdir, em,
        [(1, 5, 0x200, 0x1000, 0x1000, 0x10, 0x1000, 0x1000)])
    # segment above the user window (mmap area top + 1)
    elf("bad-vaddr-high", outdir, em,
        [(1, 5, 0x200, 0x80000000, 0x80000000, 0x10, 0x1000, 0x1000)])
    # p_filesz > p_memsz
    elf("bad-filesz", outdir, em,
        [(1, 5, 0x200, 0x50000000, 0x50000000, 0x2000, 0x1000, 0x1000)])


if __name__ == "__main__":
    main()
