#!/usr/bin/env python3
"""Write deliberately unusable filesystem images for the negative mount lit
test (tests/kernel/fs-bad.test). Each image trips one mount check and must
produce a distinct, named error (never a panic, never a generic EIO).

    mkbadfs.py <unformatted.img> <corrupt.img>

The images are 1 MiB, i.e. big enough for every detector to read its
sector, and are written from scratch so the test needs no fixture.
"""
import struct
import sys

SECTOR = 512
SECTORS = 2048


def write(path, boot):
    with open(path, "wb") as f:
        f.write(boot.ljust(SECTOR, b"\0") + bytes(SECTOR * (SECTORS - 1)))


def unformatted():
    """Nothing recognizable: no FAT signature, no ISO PVD, no ext2 magic."""
    return bytes(SECTOR)


def corrupt_fat32():
    """A FAT32 boot sector whose geometry is impossible: the data region
    starts past the end of the (claimed) volume."""
    s = bytearray(SECTOR)
    s[0:3] = b"\xEB\x58\x90"
    s[11:13] = struct.pack("<H", 512)  # bytes per sector
    s[13] = 8  # sectors per cluster
    s[14:16] = struct.pack("<H", 1)  # reserved sectors
    s[16] = 2  # number of FATs
    s[19:21] = struct.pack("<H", 0)  # total sectors (32-bit field instead)
    s[32:36] = struct.pack("<I", 100)  # total sectors
    s[36:40] = struct.pack("<I", 1000)  # sectors per FAT: 1 + 2*1000 > 100
    s[44:48] = struct.pack("<I", 2)  # root cluster
    s[48:50] = struct.pack("<H", 1)  # FSInfo sector
    s[50:52] = struct.pack("<H", 6)  # backup boot sector
    s[82:90] = b"FAT32   "
    s[510:512] = struct.pack("<H", 0xAA55)
    return bytes(s)


def main():
    if len(sys.argv) != 3:
        sys.exit("mkbadfs.py: need <unformatted.img> <corrupt.img>")
    write(sys.argv[1], unformatted())
    write(sys.argv[2], corrupt_fat32())


if __name__ == "__main__":
    main()
