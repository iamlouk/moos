//! FAT32 boot sector / BPB parsing and volume layout math.

use crate::Error;

pub const BOOT_SIGNATURE: u16 = 0xAA55;
pub const FS_TYPE_FAT32: &[u8; 8] = b"FAT32   ";
/// Minimum cluster count for a volume to be FAT32 (per the MS spec).
pub const FAT32_MIN_CLUSTERS: u32 = 65525;
/// Cluster values >= this are end-of-chain.
pub const CLUSTER_EOF_MIN: u32 = 0x0FFF_FFF8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bpb {
    pub bytes_per_sector: u16,
    pub sectors_per_cluster: u8,
    pub reserved_sectors: u16,
    pub num_fats: u8,
    pub total_sectors: u32,
    pub fat_size_32: u32,
    pub root_cluster: u32,
    pub fs_info_sector: u16,
    pub backup_boot_sector: u16,
}

fn le_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn le_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

impl Bpb {
    /// Parse + validate a 512-byte boot sector; rejects non-FAT32 volumes.
    pub fn parse(sector0: &[u8]) -> Result<Bpb, Error> {
        if sector0.len() < 512 || le_u16(sector0, 510) != BOOT_SIGNATURE {
            return Err(Error::BadBootSignature);
        }
        let bps = le_u16(sector0, 11);
        if !(512..=4096).contains(&bps) || !bps.is_power_of_two() {
            return Err(Error::UnsupportedSectorSize);
        }
        let spc = sector0[13];
        if !spc.is_power_of_two() {
            return Err(Error::NotFat32);
        }
        let fat_size_16 = le_u16(sector0, 22);
        let fat_size_32 = le_u32(sector0, 36);
        if fat_size_16 != 0 || fat_size_32 == 0 {
            return Err(Error::NotFat32); // FAT12/16 has fat_size_16 != 0
        }
        let total = {
            let t16 = le_u16(sector0, 19) as u32;
            if t16 != 0 { t16 } else { le_u32(sector0, 32) }
        };
        let bpb = Bpb {
            bytes_per_sector: bps,
            sectors_per_cluster: spc,
            reserved_sectors: le_u16(sector0, 14),
            num_fats: sector0[16],
            total_sectors: total,
            fat_size_32,
            root_cluster: le_u32(sector0, 44),
            fs_info_sector: le_u16(sector0, 48),
            backup_boot_sector: le_u16(sector0, 50),
        };
        if bpb.num_fats == 0 || bpb.reserved_sectors == 0 || bpb.root_cluster < 2 {
            return Err(Error::NotFat32);
        }
        if bpb.cluster_count() < FAT32_MIN_CLUSTERS {
            return Err(Error::NotFat32);
        }
        Ok(bpb)
    }

    pub fn fat_start_sector(&self) -> u32 {
        self.reserved_sectors as u32
    }
    pub fn data_start_sector(&self) -> u32 {
        self.reserved_sectors as u32 + self.num_fats as u32 * self.fat_size_32
    }
    pub fn cluster_count(&self) -> u32 {
        (self.total_sectors - self.data_start_sector()) / self.sectors_per_cluster as u32
    }
    /// First sector of a data cluster (cluster >= 2).
    pub fn cluster_to_sector(&self, cluster: u32) -> u64 {
        self.data_start_sector() as u64
            + (cluster as u64 - 2) * self.sectors_per_cluster as u64
    }
    /// Sector holding the FAT entry for `cluster` + offset within it.
    pub fn fat_entry_loc(&self, cluster: u32) -> (u64, usize) {
        let bps = self.bytes_per_sector as u64;
        let off = cluster as u64 * 4;
        (
            self.fat_start_sector() as u64 + off / bps,
            (off % bps) as usize,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rejects_garbage() {
        let s = [0u8; 512];
        assert_eq!(Bpb::parse(&s), Err(Error::BadBootSignature));
    }

    #[test]
    fn parse_accepts_mkfs_image() {
        use crate::block::{BlockDevice, MemDisk};
        let mut disk = MemDisk::new(64 * 2048, 512);
        crate::fat32::mkfs::mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        let mut img = vec![0u8; 512];
        disk.read_sectors(0, &mut img).unwrap();
        let bpb = Bpb::parse(&img).unwrap();
        assert_eq!(bpb.bytes_per_sector, 512);
        assert!(bpb.cluster_count() >= FAT32_MIN_CLUSTERS);
        assert_eq!(bpb.root_cluster, 2);
        // cluster 2 must be the first data sector
        assert_eq!(bpb.cluster_to_sector(2), bpb.data_start_sector() as u64);
    }
}
