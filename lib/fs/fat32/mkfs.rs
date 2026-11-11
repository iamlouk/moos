//! Minimal FAT32 formatter (write path dogfooder + test fixture generator).

use crate::block::BlockDevice;
use crate::fat32::bpb::{Bpb, BOOT_SIGNATURE};
use crate::Error;
use alloc::vec;

const SECTOR: usize = 512;
const RESERVED_SECTORS: u16 = 32;
const NUM_FATS: u8 = 2;
const FS_INFO_SECTOR: u16 = 1;
const BACKUP_BOOT_SECTOR: u16 = 6;
const MEDIA_FIXED: u8 = 0xF8;

struct Layout {
    spc: u8,
    fat_size: u32,
    total_sectors: u32,
}

fn le16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}
fn le32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// Pick sectors-per-cluster + FAT size so the volume is valid FAT32.
fn layout(total_sectors: u32) -> Result<Layout, Error> {
    let reserved = RESERVED_SECTORS as u32;
    if total_sectors <= reserved {
        return Err(Error::NoSpace);
    }
    let tmp = total_sectors - reserved;
    for spc in [1u32, 2, 4, 8, 16, 32, 64, 128] {
        // closed form: FAT must hold cluster_count + 2 entries (0/1 reserved),
        // cluster_count = (tmp - NUM_FATS*fat_size)/spc, entries/sector = SECTOR/4
        // => fat_size >= (tmp + 2*spc) / ((SECTOR/4)*spc + NUM_FATS)
        let entries_per_sector = SECTOR as u32 / 4;
        let fat_size = (tmp + 2 * spc + entries_per_sector * spc + NUM_FATS as u32 - 1)
            / (entries_per_sector * spc + NUM_FATS as u32);
        let clusters = (tmp - NUM_FATS as u32 * fat_size) / spc;
        if (crate::fat32::bpb::FAT32_MIN_CLUSTERS..0x0FFF_FFF5).contains(&clusters) {
            return Ok(Layout {
                spc: spc as u8,
                fat_size,
                total_sectors,
            });
        }
    }
    Err(Error::NoSpace) // too small to be FAT32
}

fn boot_sector(l: &Layout, label: &[u8; 11]) -> [u8; SECTOR] {
    let mut b = [0u8; SECTOR];
    b[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]); // jump
    b[3..11].copy_from_slice(b"MOOSK   "); // OEM
    le16(&mut b, 11, SECTOR as u16);
    b[13] = l.spc;
    le16(&mut b, 14, RESERVED_SECTORS);
    b[16] = NUM_FATS;
    le16(&mut b, 17, 0); // root entries (0 for FAT32)
    le16(&mut b, 19, 0); // total16 (0 => use total32)
    b[21] = MEDIA_FIXED;
    le16(&mut b, 22, 0); // fat_size_16 (0 => FAT32)
    le16(&mut b, 24, 63); // sectors per track
    le16(&mut b, 26, 255); // heads
    le32(&mut b, 28, 0); // hidden
    le32(&mut b, 32, l.total_sectors);
    le32(&mut b, 36, l.fat_size);
    le16(&mut b, 40, 0); // ext flags: both FATs active, mirrored
    le16(&mut b, 42, 0); // fs version
    le32(&mut b, 44, 2); // root cluster
    le16(&mut b, 48, FS_INFO_SECTOR);
    le16(&mut b, 50, BACKUP_BOOT_SECTOR);
    b[64] = 0x80; // drive number
    b[66] = 0x29; // extended boot signature
    le32(&mut b, 67, 0x4D4F_4F53); // volume id "MOOS"
    b[71..82].copy_from_slice(label);
    b[82..90].copy_from_slice(b"FAT32   ");
    le16(&mut b, 510, BOOT_SIGNATURE);
    b
}

fn fs_info_sector(l: &Layout) -> [u8; SECTOR] {
    let mut b = [0u8; SECTOR];
    let clusters = (l.total_sectors - RESERVED_SECTORS as u32 - NUM_FATS as u32 * l.fat_size)
        / l.spc as u32;
    le32(&mut b, 0, 0x4161_5252);
    le32(&mut b, 484, 0x6141_7272);
    le32(&mut b, 488, clusters - 1); // free clusters (root dir uses one)
    le32(&mut b, 492, 3); // next free hint
    le16(&mut b, 510, BOOT_SIGNATURE);
    b
}

/// Format `dev` (capacity in 512-byte sectors) as an empty FAT32 volume.
pub fn mkfs<B: BlockDevice>(dev: &mut B, total_sectors: u32, label: &[u8; 11]) -> Result<(), Error> {
    if dev.sector_size() != SECTOR as u32 {
        return Err(Error::UnsupportedSectorSize);
    }
    let l = layout(total_sectors)?;
    let boot = boot_sector(&l, label);
    let info = fs_info_sector(&l);
    dev.write_sectors(0, &boot)?;
    dev.write_sectors(FS_INFO_SECTOR as u64, &info)?;
    dev.write_sectors(BACKUP_BOOT_SECTOR as u64, &boot)?;

    // FAT sector 0 of every FAT: media descriptor, EOC, root dir EOF.
    let mut fat0 = vec![0u8; SECTOR];
    le32(&mut fat0, 0, 0x0FFF_FFF8);
    le32(&mut fat0, 4, 0xFFFF_FFFF);
    le32(&mut fat0, 8, 0x0FFF_FFFF); // cluster 2 (root dir) = end of chain
    for fat in 0..NUM_FATS {
        let base = RESERVED_SECTORS as u64 + fat as u64 * l.fat_size as u64;
        dev.write_sectors(base, &fat0)?;
    }
    // Zero the first FAT sectors and the root directory cluster so the
    // volume reads as empty (rest of the FAT area stays zero via fresh img).
    let zero = vec![0u8; SECTOR];
    let fat_sectors = l.fat_size as u64;
    for fat in 0..NUM_FATS as u64 {
        let base = RESERVED_SECTORS as u64 + fat * fat_sectors;
        for s in 1..fat_sectors.min(64) {
            dev.write_sectors(base + s, &zero)?;
        }
    }
    let bpb = Bpb {
        bytes_per_sector: SECTOR as u16,
        sectors_per_cluster: l.spc,
        reserved_sectors: RESERVED_SECTORS,
        num_fats: NUM_FATS,
        total_sectors: l.total_sectors,
        fat_size_32: l.fat_size,
        root_cluster: 2,
        fs_info_sector: FS_INFO_SECTOR,
        backup_boot_sector: BACKUP_BOOT_SECTOR,
    };
    let root = bpb.cluster_to_sector(2);
    for s in 0..l.spc as u64 {
        dev.write_sectors(root + s, &zero)?;
    }
    dev.flush()
}

/// Test helper: total sectors for a size in MiB at 512 B/sector.
pub fn sectors_for_mib(mib: u32) -> u32 {
    mib * 2048
}
