//! FAT32 driver (8.3 names, read+write) — one FS in the generic moos-fs crate.
//! BPB parse, FAT/cluster ops, dir entries, and the mkfs formatter in one file.

use crate::fs::{le_u16, le_u32, ATTR_DIRECTORY, ATTR_LFN, ATTR_VOLUME_ID, BOOT_SIGNATURE};
use crate::Error;

pub const FS_TYPE_FAT32: &[u8; 8] = b"FAT32   ";
/// Minimum cluster count for a volume to be FAT32 (per the MS spec).
pub const FAT32_MIN_CLUSTERS: u32 = 65525;
/// Cluster values >= this are end-of-chain.
const CLUSTER_EOF_MIN: u32 = 0x0FFF_FFF8;
/// First cluster number that holds data (0 and 1 are the media/root slots).
const FIRST_DATA_CLUSTER: u32 = 2;
/* FSInfo: free-cluster and next-free hints, guarded by two signatures */
const FSINFO_LEAD_OFF: usize = 0;
const FSINFO_STRUCT_OFF: usize = 484;
const FSINFO_FREE_OFF: usize = 488;
const FSINFO_NEXT_OFF: usize = 492;
const FSINFO_LEAD_SIG: u32 = 0x4161_5252;
const FSINFO_STRUCT_SIG: u32 = 0x6141_7272;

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
            if t16 != 0 {
                t16
            } else {
                le_u32(sector0, 32)
            }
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
        // u64 math: a corrupt image can make reserved + num_fats*fat_size or
        // total_sectors - data_start overflow/underflow u32.
        let data_start = bpb.reserved_sectors as u64 + bpb.num_fats as u64 * bpb.fat_size_32 as u64;
        if data_start >= bpb.total_sectors as u64 {
            return Err(Error::Corrupt);
        }
        let clusters = (bpb.total_sectors as u64 - data_start) / bpb.sectors_per_cluster as u64;
        if clusters < FAT32_MIN_CLUSTERS as u64 || clusters > u32::MAX as u64 {
            return Err(Error::NotFat32);
        }
        if bpb.root_cluster as u64 >= clusters + 2 {
            return Err(Error::Corrupt);
        }
        Ok(bpb)
    }

    pub fn fat_start_sector(&self) -> u32 {
        self.reserved_sectors as u32
    }
    pub fn data_start_sector(&self) -> u32 {
        self.reserved_sectors as u32 + self.num_fats as u32 * self.fat_size_32
    }
    /// Number of data clusters; only meaningful after [`Bpb::parse`] accepted.
    pub fn cluster_count(&self) -> u32 {
        let data_start =
            self.reserved_sectors as u64 + self.num_fats as u64 * self.fat_size_32 as u64;
        ((self.total_sectors as u64 - data_start) / self.sectors_per_cluster as u64) as u32
    }
    /// First sector of a data cluster (cluster >= 2).
    pub fn cluster_to_sector(&self, cluster: u32) -> u64 {
        self.data_start_sector() as u64 + (cluster as u64 - 2) * self.sectors_per_cluster as u64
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

    #[test]
    fn parse_rejects_garbage() {
        let s = [0u8; 512];
        assert_eq!(Bpb::parse(&s), Err(Error::BadBootSignature));
    }

    #[test]
    fn parse_accepts_mkfs_image() {
        use crate::block::{BlockDevice, MemDisk};
        let mut disk = MemDisk::new(64 * 2048, 512);
        crate::fat32::mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        let mut img = vec![0u8; 512];
        disk.read_sectors(0, &mut img).unwrap();
        let bpb = Bpb::parse(&img).unwrap();
        assert_eq!(bpb.bytes_per_sector, 512);
        assert!(bpb.cluster_count() >= FAT32_MIN_CLUSTERS);
        assert_eq!(bpb.root_cluster, 2);
        // cluster 2 must be the first data sector
        assert_eq!(bpb.cluster_to_sector(2), bpb.data_start_sector() as u64);
    }

    use super::*;
    use crate::block::MemDisk;
    use crate::fs::FileSystem;

    fn mounted() -> Fat32<MemDisk> {
        let mut disk = MemDisk::new(64 * 2048, 512);
        mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        Fat32::mount(disk).unwrap()
    }

    #[test]
    fn mount_and_root_is_empty() {
        let mut fs = mounted();
        let root = fs.read_dir(fs.bpb().root_cluster).unwrap();
        assert!(root.is_empty());
    }

    #[test]
    fn lookup_missing_fails() {
        let mut fs = mounted();
        assert_eq!(fs.lookup("/NOPE.TXT"), Err(Error::NotFound));
    }

    /// A deleted entry must not hide a live one later in the same directory:
    /// the slot scan used to stop at the first free slot, so writing to or
    /// deleting anything after a delete failed with NotFound.
    #[test]
    fn write_after_delete_in_same_dir() {
        let mut fs = mounted();
        fs.create("/A.TXT", crate::fs::ATTR_ARCHIVE).unwrap();
        fs.create("/B.TXT", crate::fs::ATTR_ARCHIVE).unwrap();
        fs.write_at("/A.TXT", 0, b"aa").unwrap();
        fs.write_at("/B.TXT", 0, b"bb").unwrap();
        fs.unlink("/A.TXT").unwrap();
        // B.TXT now sits after the deleted slot
        assert_eq!(fs.write_at("/B.TXT", 2, b"!").unwrap(), 1);
        let e = fs.lookup("/B.TXT").unwrap();
        let mut buf = [0u8; 8];
        let n = fs
            .read_entry(e.first_cluster, e.size as u64, 0, &mut buf)
            .unwrap();
        assert_eq!(&buf[..n], b"bb!");
        fs.unlink("/B.TXT").unwrap();
        assert_eq!(fs.lookup("/B.TXT"), Err(Error::NotFound));
    }

    /// The incremental free-cluster count must match a full FAT recount —
    /// it feeds FSInfo, and flushing used to recount the whole FAT per write.
    #[test]
    fn free_count_tracks_alloc_and_free() {
        let mut fs = mounted();
        let before = fs.free_clusters;
        fs.create("/A.TXT", 0x20).unwrap();
        fs.write_at("/A.TXT", 0, &[0xAAu8; 4096]).unwrap();
        assert!(fs.free_clusters < before);
        let recount = fs.count_free().unwrap();
        assert_eq!(fs.free_clusters, recount);
        fs.unlink("/A.TXT").unwrap();
        assert_eq!(fs.free_clusters, before);
        fs.create("/B.TXT", 0x20).unwrap();
        fs.write_at("/B.TXT", 0, b"bb").unwrap();
        let recount = fs.count_free().unwrap();
        assert_eq!(fs.free_clusters, recount);
    }

    #[test]
    fn short_name_roundtrip() {
        assert_eq!(&to_short_name("hello.txt"), b"HELLO   TXT");
        assert_eq!(&to_short_name("A"), b"A          ");
    }

    /// Hand-write a HELLO.TXT into a fresh image, then read it through the FS.
    #[test]
    fn read_file_roundtrip() {
        use crate::fat32::Bpb;
        let mut disk = MemDisk::new(64 * 2048, 512);
        mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        let mut s0 = vec![0u8; 512];
        disk.read_sectors(0, &mut s0).unwrap();
        let bpb = Bpb::parse(&s0).unwrap();

        let content = b"Hello, FAT32!\n";
        // data in cluster 3
        let mut data = vec![0u8; 512];
        data[..content.len()].copy_from_slice(content);
        disk.write_sectors(bpb.cluster_to_sector(3), &data).unwrap();
        // FAT[3] = EOF in both FATs
        let (fat_sec, fat_off) = bpb.fat_entry_loc(3);
        for fat in 0..bpb.num_fats as u64 {
            let mut s = vec![0u8; 512];
            disk.read_sectors(
                bpb.fat_start_sector() as u64
                    + fat * bpb.fat_size_32 as u64
                    + (fat_sec - bpb.fat_start_sector() as u64),
                &mut s,
            )
            .unwrap();
            let _ = fat_sec;
            let off = fat_off;
            s[off..off + 4].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
            disk.write_sectors(
                bpb.fat_start_sector() as u64
                    + fat * bpb.fat_size_32 as u64
                    + (fat_sec - bpb.fat_start_sector() as u64),
                &s,
            )
            .unwrap();
        }
        // root dir entry for HELLO.TXT in cluster 2
        let mut dir = vec![0u8; 512];
        dir[0..11].copy_from_slice(b"HELLO   TXT");
        dir[11] = 0x20; // archive
        dir[20..22].copy_from_slice(&0u16.to_le_bytes()); // cluster hi
        dir[26..28].copy_from_slice(&3u16.to_le_bytes()); // cluster lo
        dir[28..32].copy_from_slice(&(content.len() as u32).to_le_bytes());
        disk.write_sectors(bpb.cluster_to_sector(2), &dir).unwrap();

        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.read_dir(fs.bpb().root_cluster).unwrap();
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].display_name(), "HELLO.TXT");
        let e = fs.lookup("/hello.txt").unwrap();
        let mut buf = vec![0u8; 64];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], content);
        // offset read
        let n = fs.read_file(&e, 7, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"FAT32!\n");
    }

    #[test]
    fn write_then_read_roundtrip() {
        let mut fs = mounted();
        fs.create("/A.TXT", 0x20).unwrap();
        let data = b"hello fat32 write path";
        let n = fs.write_at("/A.TXT", 0, data).unwrap();
        assert_eq!(n, data.len());
        let e = fs.lookup("/a.txt").unwrap();
        assert_eq!(e.size as usize, data.len());
        let mut buf = vec![0u8; 64];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], data);
        // persists across remount
        let disk = fs.into_inner();
        let mut fs2 = Fat32::mount(disk).unwrap();
        let e = fs2.lookup("/A.TXT").unwrap();
        let n = fs2.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], data);
    }

    #[test]
    fn write_spans_multiple_clusters() {
        let mut fs = mounted();
        fs.create("/BIG.BIN", 0x20).unwrap();
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        fs.write_at("/BIG.BIN", 0, &data).unwrap();
        // overwrite the middle
        fs.write_at("/BIG.BIN", 2048, &[0xAA; 100]).unwrap();
        let e = fs.lookup("/BIG.BIN").unwrap();
        assert_eq!(e.size, 5000);
        let mut buf = vec![0u8; 5000];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(n, 5000);
        for (i, b) in buf.iter().enumerate() {
            let want = if (2048..2148).contains(&i) {
                0xAA
            } else {
                (i as u32 % 251) as u8
            };
            assert_eq!(*b, want, "mismatch at {i}");
        }
    }

    /// truncate is the third size-changing op: shrink must free the tail
    /// clusters (FSInfo accounting included), grow must zero-fill.
    #[test]
    fn truncate_shrink_and_grow() {
        let mut fs = mounted();
        fs.create("/T.BIN", crate::fs::ATTR_ARCHIVE).unwrap();
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        fs.write_at("/T.BIN", 0, &data).unwrap();
        let full = fs.free_clusters;
        let cb = fs.dev.sector_size() as u64 * fs.bpb.sectors_per_cluster as u64;
        let mut h = fs.open("/T.BIN", false, 0).unwrap();
        // shrink to 100 bytes: one cluster left, the rest freed
        fs.truncate_handle(&mut h, 100).unwrap();
        assert_eq!(h.entry.size, 100);
        assert_eq!(fs.free_clusters, full + (5000u64.div_ceil(cb) - 1) as u32);
        let recount = fs.count_free().unwrap();
        assert_eq!(fs.free_clusters, recount);
        assert_eq!(fs.lookup("/T.BIN").unwrap().size, 100);
        let mut buf = vec![0u8; 6000];
        let e = fs.lookup("/T.BIN").unwrap();
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(n, 100);
        assert_eq!(&buf[..100], &data[..100]);
        // grow past the old EOF: the gap must read as zeros, not old data
        fs.truncate_handle(&mut h, 2500).unwrap();
        let e = fs.lookup("/T.BIN").unwrap();
        assert_eq!(e.size, 2500);
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(n, 2500);
        assert_eq!(&buf[..100], &data[..100]);
        assert!(
            buf[100..2500].iter().all(|b| *b == 0),
            "gap not zero-filled"
        );
        // truncate to 0 drops the chain entirely
        fs.truncate_handle(&mut h, 0).unwrap();
        assert_eq!(h.entry.size, 0);
        assert_eq!(h.entry.first_cluster, 0);
        assert_eq!(
            fs.free_clusters,
            full + (5000u64.div_ceil(cb) - 1) as u32 + 1
        );
        let recount = fs.count_free().unwrap();
        assert_eq!(fs.free_clusters, recount);
        // and the empty file persists across remount
        fs.flush().unwrap();
        let disk = fs.into_inner();
        let mut fs2 = Fat32::mount(disk).unwrap();
        let e = fs2.lookup("/T.BIN").unwrap();
        assert_eq!(e.size, 0);
        assert_eq!(e.first_cluster, 0);
    }

    /// A write past EOF after a shrink must not resurrect the old bytes of
    /// the (reused) cluster tail.
    #[test]
    fn write_past_eof_zero_fills_the_gap() {
        let mut fs = mounted();
        fs.create("/G.TXT", crate::fs::ATTR_ARCHIVE).unwrap();
        fs.write_at("/G.TXT", 0, &[0xEEu8; 200]).unwrap();
        let mut h = fs.open("/G.TXT", false, 0).unwrap();
        fs.truncate_handle(&mut h, 10).unwrap();
        fs.write_handle(&mut h, 20, b"hi").unwrap();
        let e = fs.lookup("/G.TXT").unwrap();
        assert_eq!(e.size, 22);
        let mut buf = vec![0u8; 32];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(n, 22);
        assert!(buf[10..20].iter().all(|b| *b == 0), "stale gap bytes");
        assert_eq!(&buf[20..22], b"hi");
    }

    #[test]
    fn mkdir_nested_and_unlink() {
        let mut fs = mounted();
        fs.mkdir("/DIR").unwrap();
        fs.create("/DIR/B.TXT", 0x20).unwrap();
        fs.write_at("/DIR/B.TXT", 0, b"nested").unwrap();
        let e = fs.lookup("/dir/b.txt").unwrap();
        let mut buf = vec![0u8; 16];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"nested");
        // rm of non-empty dir fails, then works after unlink
        assert!(fs.unlink("/DIR").is_err());
        fs.unlink("/DIR/B.TXT").unwrap();
        assert_eq!(fs.lookup("/DIR/B.TXT"), Err(Error::NotFound));
        fs.unlink("/DIR").unwrap();
        assert!(fs.read_dir(fs.bpb().root_cluster).unwrap().is_empty());
        fs.flush().unwrap();
    }

    /// Hand-build a valid FAT32 boot sector (512 B sectors) with the given
    /// geometry fields, for malformed-image tests.
    fn boot_sector_with(
        total_sectors: u32,
        spc: u8,
        fat_size: u32,
        root_cluster: u32,
    ) -> [u8; 512] {
        let mut b = [0u8; 512];
        b[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
        le16(&mut b, 11, 512);
        b[13] = spc;
        le16(&mut b, 14, 32); // reserved
        b[16] = 2; // num fats
        le16(&mut b, 19, 0);
        le32(&mut b, 32, total_sectors);
        le32(&mut b, 36, fat_size);
        le32(&mut b, 44, root_cluster);
        b[82..90].copy_from_slice(b"FAT32   ");
        le16(&mut b, 510, BOOT_SIGNATURE);
        b
    }

    #[test]
    fn parse_rejects_undersized_geometry_without_panic() {
        // valid FAT32-looking BPB but total_sectors < reserved + fats*fat_size:
        // cluster_count() would underflow u32 (panic in debug, wrap in release)
        let mut s = boot_sector_with(100, 1, 1000, 2);
        s[22] = 0; // fat_size_16 stays 0
        assert_eq!(Bpb::parse(&s), Err(Error::Corrupt));
        // root cluster past the data region
        let mut s = boot_sector_with(64 * 2048, 1, 1009, 0x0FFF_FFF0);
        let _ = &mut s;
        assert_eq!(Bpb::parse(&s), Err(Error::Corrupt));
    }

    #[test]
    fn mount_rejects_bpb_larger_than_device() {
        let mut disk = MemDisk::new(1024, 512); // 512 KiB device
        let boot = boot_sector_with(64 * 2048, 1, 1009, 2); // claims 64 MiB
        disk.write_sectors(0, &boot).unwrap();
        assert!(matches!(Fat32::mount(disk), Err(Error::Corrupt)));
    }

    /// Point FAT[3] at `val` in both FATs of a fresh mkfs image.
    fn set_fat3(disk: &mut MemDisk, val: u32) {
        let mut s0 = vec![0u8; 512];
        disk.read_sectors(0, &mut s0).unwrap();
        let bpb = Bpb::parse(&s0).unwrap();
        let (sec, off) = bpb.fat_entry_loc(3);
        for fat in 0..bpb.num_fats as u64 {
            let s = bpb.fat_start_sector() as u64
                + fat * bpb.fat_size_32 as u64
                + (sec - bpb.fat_start_sector() as u64);
            let mut buf = vec![0u8; 512];
            disk.read_sectors(s, &mut buf).unwrap();
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
            disk.write_sectors(s, &buf).unwrap();
        }
    }

    #[test]
    fn chain_rejects_fat_loop_and_out_of_range() {
        let mut disk = MemDisk::new(64 * 2048, 512);
        mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        // self-loop: FAT[3] = 3 must terminate with Corrupt, not spin forever
        set_fat3(&mut disk, 3);
        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.chain(3), Err(Error::Corrupt));
        // two-node loop 3 <-> 4
        let mut disk = MemDisk::new(64 * 2048, 512);
        mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        set_fat3(&mut disk, 4);
        {
            let mut s0 = vec![0u8; 512];
            disk.read_sectors(0, &mut s0).unwrap();
            let bpb = Bpb::parse(&s0).unwrap();
            let (sec, off) = bpb.fat_entry_loc(4);
            for fat in 0..bpb.num_fats as u64 {
                let s = bpb.fat_start_sector() as u64
                    + fat * bpb.fat_size_32 as u64
                    + (sec - bpb.fat_start_sector() as u64);
                let mut buf = vec![0u8; 512];
                disk.read_sectors(s, &mut buf).unwrap();
                buf[off..off + 4].copy_from_slice(&3u32.to_le_bytes());
                disk.write_sectors(s, &buf).unwrap();
            }
        }
        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.chain(3), Err(Error::Corrupt));
        // out-of-range link (cluster 1 is reserved, not EOF)
        let mut disk = MemDisk::new(64 * 2048, 512);
        mkfs(&mut disk, 64 * 2048, b"NO NAME    ").unwrap();
        set_fat3(&mut disk, 1);
        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.chain(3), Err(Error::Corrupt));
        // first cluster itself out of range
        assert_eq!(fs.chain(0x0FFF_FFF0), Err(Error::Corrupt));
        // empty file (cluster 0) is an empty chain, not an error
        assert_eq!(fs.chain(0).unwrap(), Vec::<u32>::new());
    }

    #[test]
    fn write_past_4gib_is_rejected() {
        let mut fs = mounted();
        fs.create("/A.TXT", 0x20).unwrap();
        assert_eq!(
            fs.write_at("/A.TXT", u64::MAX - 3, &[0u8; 8]),
            Err(Error::NoSpace)
        );
        assert_eq!(
            fs.write_at("/A.TXT", u32::MAX as u64, &[0u8; 1]),
            Err(Error::NoSpace)
        );
    }

    /// Hand-built FAT32 image with sectors_per_cluster = 2 (needs >= ~128 MiB to
    /// reach the 65525-cluster minimum): dir entries past the first sector of a
    /// cluster must land in the second sector, not panic.
    #[test]
    fn dir_entries_across_cluster_sectors_spc2() {
        const TOTAL: u32 = 128 * 2048; // 128 MiB
        const SPC: u8 = 2;
        const FAT_SIZE: u32 = 1016; // ceil((TOTAL-32 + 2*SPC) / (128*SPC + 2))
        let mut disk = MemDisk::new(TOTAL as u64, 512);
        let boot = boot_sector_with(TOTAL, SPC, FAT_SIZE, 2);
        disk.write_sectors(0, &boot).unwrap();
        // FAT sector 0 of both FATs: media, EOC, root cluster EOF
        let mut fat0 = vec![0u8; 512];
        fat0[0..4].copy_from_slice(&0x0FFF_FFF8u32.to_le_bytes());
        fat0[4..8].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        fat0[8..12].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
        for fat in 0..2u64 {
            disk.write_sectors(32 + fat * FAT_SIZE as u64, &fat0)
                .unwrap();
        }
        // zero the root dir cluster (2 sectors)
        let bpb = Bpb::parse(&boot).unwrap();
        let zero = vec![0u8; 1024];
        disk.write_sectors(bpb.cluster_to_sector(2), &zero).unwrap();

        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.bpb().sectors_per_cluster, SPC);
        // 16 entries fit in the first 512-byte sector; #17..#20 are in sector 2
        for i in 0..20u8 {
            let name = alloc::format!("/F{i:02}.TXT");
            fs.create(&name, 0x20).unwrap();
        }
        let entries = fs.read_dir(fs.bpb().root_cluster).unwrap();
        assert_eq!(entries.len(), 20);
        // write to the last file: its dir entry lives in the cluster's 2nd sector
        let n = fs.write_at("/F19.TXT", 0, b"second sector").unwrap();
        assert_eq!(n, 13);
        let e = fs.lookup("/f19.txt").unwrap();
        let mut buf = vec![0u8; 32];
        let n = fs.read_file(&e, 0, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"second sector");
        // and unlink it again (entry deletion in the 2nd sector)
        fs.unlink("/F19.TXT").unwrap();
        assert_eq!(fs.lookup("/F19.TXT"), Err(Error::NotFound));
        assert_eq!(fs.read_dir(fs.bpb().root_cluster).unwrap().len(), 19);
    }
}

use crate::block::BlockDevice;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

const DIR_ENTRY_SIZE: usize = 32;
const DIR_END: u8 = 0x00;
const DIR_DELETED: u8 = 0xE5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: [u8; 11],
    pub attr: u8,
    pub first_cluster: u32,
    pub size: u32,
}

impl DirEntry {
    pub fn is_dir(&self) -> bool {
        self.attr & ATTR_DIRECTORY != 0
    }
    /// 8.3 name as "NAME.EXT" (dot dropped for extensions-less names).
    pub fn display_name(&self) -> String {
        if &self.name[0..1] == b"/" {
            return "/".to_string();
        }
        let base_end = self.name[..8].iter().position(|&c| c == b' ').unwrap_or(8);
        let ext_end = self.name[8..].iter().position(|&c| c == b' ').unwrap_or(3);
        let mut s = String::new();
        s.push_str(core::str::from_utf8(&self.name[..base_end]).unwrap_or("?"));
        if ext_end > 0 {
            s.push('.');
            s.push_str(core::str::from_utf8(&self.name[8..8 + ext_end]).unwrap_or("?"));
        }
        s
    }
}

pub struct Fat32<B: BlockDevice> {
    dev: B,
    bpb: Bpb,
    /// free clusters, kept incrementally: the FSInfo count is a hint only
    free_clusters: u32,
    /// allocation hint so a run of allocations does not rescan the whole FAT
    next_free: u32,
}

impl<B: BlockDevice> Fat32<B> {
    pub fn mount(mut dev: B) -> Result<Self, Error> {
        let ss = dev.sector_size() as usize;
        let mut sector = alloc::vec![0u8; ss];
        dev.read_sectors(0, &mut sector)?;
        let bpb = Bpb::parse(&sector)?;
        if bpb.bytes_per_sector as usize != ss {
            return Err(Error::UnsupportedSectorSize);
        }
        if bpb.total_sectors as u64 > dev.num_sectors() {
            return Err(Error::Corrupt); // BPB claims more sectors than the device has
        }
        let mut fs = Fat32 {
            dev,
            bpb,
            free_clusters: 0,
            next_free: FIRST_DATA_CLUSTER,
        };
        fs.free_clusters = fs.load_free_count()?;
        Ok(fs)
    }

    /// FSInfo's free-cluster hint, or one full FAT scan when it is missing or
    /// implausible (the count is advisory: allocation always scans the FAT).
    fn load_free_count(&mut self) -> Result<u32, Error> {
        let ss = self.dev.sector_size() as usize;
        let mut info = alloc::vec![0u8; ss];
        self.read_at(self.bpb.fs_info_sector as u64, &mut info)?;
        let max = self.bpb.cluster_count();
        if le_u32(&info, FSINFO_LEAD_OFF) != FSINFO_LEAD_SIG
            || le_u32(&info, FSINFO_STRUCT_OFF) != FSINFO_STRUCT_SIG
        {
            return self.count_free();
        }
        let next = le_u32(&info, FSINFO_NEXT_OFF);
        if (FIRST_DATA_CLUSTER..FIRST_DATA_CLUSTER + max).contains(&next) {
            self.next_free = next;
        }
        let free = le_u32(&info, FSINFO_FREE_OFF);
        if free > max {
            return self.count_free();
        }
        Ok(free)
    }

    /// Count free clusters by walking the FAT (mount fallback only).
    fn count_free(&mut self) -> Result<u32, Error> {
        let max = self.bpb.cluster_count() + FIRST_DATA_CLUSTER;
        let mut free = 0u32;
        for c in FIRST_DATA_CLUSTER..max {
            if self.fat_entry(c)? == 0 {
                free += 1;
            }
        }
        Ok(free)
    }

    pub fn bpb(&self) -> &Bpb {
        &self.bpb
    }

    fn read_at(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        let nsec = buf.len() as u64 / ss;
        if !(buf.len() as u64).is_multiple_of(ss)
            || lba
                .checked_add(nsec)
                .is_none_or(|e| e > self.dev.num_sectors())
        {
            return Err(Error::Io);
        }
        self.dev.read_sectors(lba, buf)
    }

    /// FAT entry for `cluster` (masked to 28 bits).
    pub fn fat_entry(&mut self, cluster: u32) -> Result<u32, Error> {
        let (sector, off) = self.bpb.fat_entry_loc(cluster);
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        Ok(u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) & 0x0FFF_FFFF)
    }

    /// Cluster chain starting at `first`, terminating at EOF/bad (loop-guarded).
    pub fn chain(&mut self, first: u32) -> Result<Vec<u32>, Error> {
        let mut out = Vec::new();
        if first < 2 {
            return Ok(out); // 0/1 = no cluster (empty file)
        }
        let max = self.bpb.cluster_count() + 2;
        if !(2..max).contains(&first) {
            return Err(Error::Corrupt);
        }
        let mut c = first;
        while (2..max).contains(&c) {
            out.push(c);
            // a chain can never be longer than the cluster count; this bound
            // also terminates FAT loops (e.g. 3 -> 4 -> 3)
            if out.len() as u32 >= max {
                return Err(Error::Corrupt);
            }
            let next = self.fat_entry(c)?;
            if next >= CLUSTER_EOF_MIN || next == 0x0FFF_FFF7 {
                break;
            }
            if !(2..max).contains(&next) {
                return Err(Error::Corrupt);
            }
            c = next;
        }
        Ok(out)
    }

    fn read_cluster(&mut self, cluster: u32, buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        if buf.len() != ss * spc {
            return Err(Error::Io);
        }
        self.read_at(self.bpb.cluster_to_sector(cluster), buf)
    }

    /// All live entries of a directory cluster chain.
    pub fn read_dir(&mut self, dir_cluster: u32) -> Result<Vec<DirEntry>, Error> {
        let chain = self.chain(dir_cluster)?;
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let mut cluster_buf = alloc::vec![0u8; ss * spc];
        let mut out = Vec::new();
        'clusters: for c in chain {
            self.read_cluster(c, &mut cluster_buf)?;
            for chunk in cluster_buf.chunks(DIR_ENTRY_SIZE) {
                match chunk[0] {
                    DIR_END => break 'clusters,
                    DIR_DELETED => continue,
                    _ => {}
                }
                let attr = chunk[11];
                if attr & ATTR_LFN == ATTR_LFN || attr & ATTR_VOLUME_ID != 0 {
                    continue; // LFN entries + volume label skipped (v1: 8.3 only)
                }
                if &chunk[0..11] == b".          " || &chunk[0..11] == b"..         " {
                    continue; // dot entries are not real content
                }
                let mut name = [0u8; 11];
                name.copy_from_slice(&chunk[0..11]);
                out.push(DirEntry {
                    name,
                    attr,
                    first_cluster: u16::from_le_bytes([chunk[26], chunk[27]]) as u32
                        | (u16::from_le_bytes([chunk[20], chunk[21]]) as u32) << 16,
                    size: u32::from_le_bytes([chunk[28], chunk[29], chunk[30], chunk[31]]),
                });
            }
        }
        Ok(out)
    }

    /// Look up `path` ("/" or "a/b/c", 8.3 names, case-insensitive-ish).
    pub fn lookup(&mut self, path: &str) -> Result<DirEntry, Error> {
        let mut cluster = self.bpb.root_cluster;
        let mut result = None;
        for comp in path.split('/').filter(|s| !s.is_empty()) {
            let entries = self.read_dir(cluster)?;
            let want = to_short_name(comp);
            let entry = entries
                .into_iter()
                .find(|e| e.name == want)
                .ok_or(Error::NotFound)?;
            if entry.is_dir() {
                cluster = entry.first_cluster;
            }
            result = Some(entry);
        }
        match result {
            Some(e) => Ok(e),
            // "/" itself: synthesize the root directory entry
            None => Ok(DirEntry {
                name: *b"/          ",
                attr: ATTR_DIRECTORY,
                first_cluster: self.bpb.root_cluster,
                size: 0,
            }),
        }
    }

    /// Read up to `buf.len()` bytes of a file at `offset`; returns bytes read.
    pub fn read_file(
        &mut self,
        entry: &DirEntry,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        if entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        self.read_entry(entry.first_cluster, entry.size as u64, offset, buf)
    }

    /// Read by entry identity (first cluster + size), not by path — the
    /// core of handle-based reads (works after the path was unlinked).
    pub fn read_entry(
        &mut self,
        first_cluster: u32,
        size: u64,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        if offset >= size {
            return Ok(0);
        }
        let want = (size - offset).min(buf.len() as u64) as usize;
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let cluster_bytes = ss * spc;
        let mut done = 0usize;
        if first_cluster >= 2 {
            for c in self.chain(first_cluster)? {
                let rel = offset + done as u64;
                let in_cluster = rel as usize % cluster_bytes;
                let n = (cluster_bytes - in_cluster).min(want - done);
                let mut cbuf = alloc::vec![0u8; cluster_bytes];
                self.read_cluster(c, &mut cbuf)?;
                buf[done..done + n].copy_from_slice(&cbuf[in_cluster..in_cluster + n]);
                done += n;
                if done == want {
                    break;
                }
            }
        }
        Ok(done)
    }

    pub fn into_inner(self) -> B {
        self.dev
    }

    fn write_sector_at(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        let ss = self.dev.sector_size() as u64;
        let nsec = buf.len() as u64 / ss;
        if !(buf.len() as u64).is_multiple_of(ss)
            || lba
                .checked_add(nsec)
                .is_none_or(|e| e > self.dev.num_sectors())
        {
            return Err(Error::Io);
        }
        self.dev.write_sectors(lba, buf)
    }

    /// Set a FAT entry (28 bits used, top nibble preserved), mirrored to all FATs.
    pub fn set_fat(&mut self, cluster: u32, val: u32) -> Result<(), Error> {
        let (sec, off) = self.bpb.fat_entry_loc(cluster);
        let ss = self.dev.sector_size() as usize;
        let fat0 = self.bpb.fat_start_sector() as u64;
        for fat in 0..self.bpb.num_fats as u64 {
            let s = fat0 + fat * self.bpb.fat_size_32 as u64 + (sec - fat0);
            let mut buf = alloc::vec![0u8; ss];
            self.read_at(s, &mut buf)?;
            let old = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
            let new = (old & 0xF000_0000) | (val & 0x0FFF_FFFF);
            buf[off..off + 4].copy_from_slice(&new.to_le_bytes());
            self.write_sector_at(s, &buf)?;
        }
        Ok(())
    }

    /// Allocate a free cluster (marked EOF); Err(NoSpace) when full.
    pub fn alloc_cluster(&mut self) -> Result<u32, Error> {
        let max = self.bpb.cluster_count() + FIRST_DATA_CLUSTER;
        let start = self.next_free.clamp(FIRST_DATA_CLUSTER, max);
        // scan from the hint, then wrap: one free run does not restart at 2
        for range in [start..max, FIRST_DATA_CLUSTER..start] {
            for c in range {
                if self.fat_entry(c)? != 0 {
                    continue;
                }
                self.set_fat(c, CLUSTER_EOF_MIN)?;
                // zero the whole cluster so file tails read back as zeros
                let ss = self.dev.sector_size() as usize;
                let zero = alloc::vec![0u8; ss * self.bpb.sectors_per_cluster as usize];
                self.write_sector_at(self.bpb.cluster_to_sector(c), &zero)?;
                self.next_free = c + 1;
                self.free_clusters = self.free_clusters.saturating_sub(1);
                return Ok(c);
            }
        }
        Err(Error::NoSpace)
    }

    fn free_chain(&mut self, first: u32) -> Result<(), Error> {
        for c in self.chain(first)? {
            self.set_fat(c, 0)?;
            self.free_clusters = self.free_clusters.saturating_add(1);
            self.next_free = self.next_free.min(c);
        }
        Ok(())
    }

    /// Extend the chain of `first` until it covers `needed_bytes`; returns the chain.
    fn ensure_chain(&mut self, first: u32, needed_bytes: u64) -> Result<Vec<u32>, Error> {
        let cb = (self.dev.sector_size() as u64) * (self.bpb.sectors_per_cluster as u64);
        let mut chain = self.chain(first)?;
        while (chain.len() as u64) * cb < needed_bytes {
            let c = self.alloc_cluster()?;
            self.set_fat(*chain.last().unwrap(), c)?;
            chain.push(c);
        }
        Ok(chain)
    }

    /// Zero the bytes in `[from, to)` of a file whose clusters are `chain`
    /// (the chain must already cover `to`).
    fn zero_range(&mut self, chain: &[u32], from: u64, to: u64) -> Result<(), Error> {
        let ss = self.dev.sector_size() as usize;
        let cb = ss * self.bpb.sectors_per_cluster as usize;
        let mut pos = from;
        while pos < to {
            let idx = (pos / cb as u64) as usize;
            let start = (pos % cb as u64) as usize;
            let n = (cb - start).min((to - pos) as usize);
            let Some(&c) = chain.get(idx) else {
                return Err(Error::Corrupt);
            };
            let mut buf = alloc::vec![0u8; cb];
            self.read_cluster(c, &mut buf)?;
            buf[start..start + n].fill(0);
            self.write_sector_at(self.bpb.cluster_to_sector(c), &buf)?;
            pos += n as u64;
        }
        Ok(())
    }

    /// Set the size of `entry` (a file in dir `dir`): shrink frees the tail
    /// clusters and terminates the chain, grow allocates zero-filled clusters.
    /// Returns (first cluster, new size); the dir entry is only rewritten with
    /// `persist` (a handle unlinked while open has no live entry).
    fn truncate_impl(
        &mut self,
        dir: u32,
        name: &[u8; 11],
        entry: &crate::fs::DirEntry,
        size: u64,
        persist: bool,
    ) -> Result<(u32, u64), Error> {
        if entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        if size > u32::MAX as u64 {
            return Err(Error::NoSpace); // FAT sizes are 32-bit
        }
        let old = entry.size;
        if size == old {
            return Ok((entry.first_cluster, old));
        }
        let ss = self.dev.sector_size() as u64;
        let cb = ss * self.bpb.sectors_per_cluster as u64;
        let mut first = entry.first_cluster;
        if size == 0 {
            // publish the empty entry BEFORE the chain becomes free, so a
            // failure in between leaks clusters instead of corrupting the FS
            if persist {
                self.update_entry(dir, name, 0, 0)?;
            }
            if first >= 2 {
                self.free_chain(first)?;
            }
            return Ok((0, 0));
        }
        if first < 2 {
            first = self.alloc_cluster()?;
        }
        let chain = self.ensure_chain(first, size)?;
        if size > old {
            self.zero_range(&chain, old, size)?;
        }
        if persist {
            self.update_entry(dir, name, first, size as u32)?;
        }
        let keep = size.div_ceil(cb) as usize;
        if chain.len() > keep {
            self.set_fat(chain[keep - 1], CLUSTER_EOF_MIN)?;
            for &c in &chain[keep..] {
                self.set_fat(c, 0)?;
                self.free_clusters = self.free_clusters.saturating_add(1);
                self.next_free = self.next_free.min(c);
            }
        }
        Ok((first, size))
    }

    fn entry_bytes(name: &[u8; 11], attr: u8, cluster: u32, size: u32) -> [u8; DIR_ENTRY_SIZE] {
        let mut e = [0u8; DIR_ENTRY_SIZE];
        e[0..11].copy_from_slice(name);
        e[11] = attr;
        e[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        e[28..32].copy_from_slice(&size.to_le_bytes());
        e
    }

    /// Locate a writable dir slot: existing entry with `name`, else first free.
    /// Returns (cluster, byte offset within that cluster, exists).
    fn dir_slot(&mut self, dir_cluster: u32, name: &[u8; 11]) -> Result<(u32, usize, bool), Error> {
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let cb = ss * spc;
        let chain = self.chain(dir_cluster)?;
        // A free slot is only a CANDIDATE: a deleted entry before `name` must
        // not hide it, so the whole directory is scanned before falling back.
        let mut free: Option<(u32, usize)> = None;
        for &c in &chain {
            let mut buf = alloc::vec![0u8; cb];
            self.read_cluster(c, &mut buf)?;
            for (i, chunk) in buf.chunks(DIR_ENTRY_SIZE).enumerate() {
                if &chunk[0..11] == name {
                    return Ok((c, i * DIR_ENTRY_SIZE, true));
                }
                if free.is_none() && (chunk[0] == DIR_END || chunk[0] == DIR_DELETED) {
                    free = Some((c, i * DIR_ENTRY_SIZE));
                }
            }
        }
        if let Some((c, off)) = free {
            return Ok((c, off, false));
        }
        // no free slot: extend the directory by one cluster
        let c = self.alloc_cluster()?;
        self.set_fat(*chain.last().unwrap(), c)?;
        Ok((c, 0, false))
    }

    /// Sector + in-sector offset of a cluster-relative byte offset.
    fn slot_sector_off(&self, cluster: u32, off: usize) -> (u64, usize) {
        let ss = self.dev.sector_size() as usize;
        (
            self.bpb.cluster_to_sector(cluster) + (off / ss) as u64,
            off % ss,
        )
    }

    fn write_entry(
        &mut self,
        dir_cluster: u32,
        name: &[u8; 11],
        entry: &[u8; DIR_ENTRY_SIZE],
    ) -> Result<(), Error> {
        let (c, off, exists) = self.dir_slot(dir_cluster, name)?;
        if exists {
            return Err(Error::Io); // caller must check existence first
        }
        let (sector, off) = self.slot_sector_off(c, off);
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        buf[off..off + DIR_ENTRY_SIZE].copy_from_slice(entry);
        self.write_sector_at(sector, &buf)
    }

    /// Update cluster/size of an existing dir entry (in its parent dir).
    fn update_entry(
        &mut self,
        dir_cluster: u32,
        name: &[u8; 11],
        cluster: u32,
        size: u32,
    ) -> Result<(), Error> {
        let (c, off, exists) = self.dir_slot(dir_cluster, name)?;
        if !exists {
            return Err(Error::NotFound);
        }
        let (sector, off) = self.slot_sector_off(c, off);
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        buf[off + 20..off + 22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        buf[off + 26..off + 28].copy_from_slice(&(cluster as u16).to_le_bytes());
        buf[off + 28..off + 32].copy_from_slice(&size.to_le_bytes());
        self.write_sector_at(sector, &buf)
    }

    /// Split "/a/b/c" into (parent dir path, short name).
    fn split_parent(path: &str) -> (String, [u8; 11]) {
        let trimmed = path.trim_matches('/');
        let (parent, name) = match trimmed.rfind('/') {
            Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
            None => ("", trimmed),
        };
        let parent = if parent.is_empty() {
            "/".to_string()
        } else {
            format!("/{parent}")
        };
        (parent, to_short_name(name))
    }

    fn parent_cluster(&mut self, parent_path: &str) -> Result<u32, Error> {
        if parent_path == "/" {
            Ok(self.bpb.root_cluster)
        } else {
            let e = self.lookup(parent_path)?;
            if !e.is_dir() {
                return Err(Error::NotADirectory);
            }
            Ok(e.first_cluster)
        }
    }

    /// Create a file/dir entry (no cluster yet); returns the existing entry if present.
    pub fn create(&mut self, path: &str, attr: u8) -> Result<DirEntry, Error> {
        let (parent, name) = Self::split_parent(path);
        if let Ok(e) = self.lookup(path) {
            return Ok(e);
        }
        let dir = self.parent_cluster(&parent)?;
        let entry = DirEntry {
            name,
            attr,
            first_cluster: 0,
            size: 0,
        };
        self.write_entry(dir, &name, &Self::entry_bytes(&name, attr, 0, 0))?;
        Ok(entry)
    }

    /// Write `data` at `offset` in the file at `path`, growing the chain as needed.
    pub fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let e = self.lookup(path)?;
        if e.is_dir() {
            return Err(Error::IsADirectory);
        }
        let (parent, name) = Self::split_parent(path);
        let dir = self.parent_cluster(&parent)?;
        let e: crate::fs::DirEntry = e.into();
        let (done, _, _) = self.write_impl(dir, &name, &e, offset, data, true)?;
        Ok(done)
    }

    /// Write by entry identity (parent dir cluster + short name + entry
    /// snapshot); returns (bytes written, new first cluster, new size).
    /// With `persist`, the dir entry is updated on disk; without it
    /// (handle unlinked while open — the entry slot is already marked
    /// deleted), only the handle's snapshot changes. The core of
    /// handle-based writes.
    fn write_impl(
        &mut self,
        dir: u32,
        name: &[u8; 11],
        entry: &crate::fs::DirEntry,
        offset: u64,
        data: &[u8],
        persist: bool,
    ) -> Result<(usize, u32, u64), Error> {
        let size = entry.size;
        let mut first = entry.first_cluster;
        if first < 2 {
            first = self.alloc_cluster()?;
            if persist {
                self.update_entry(dir, name, first, 0)?;
            }
        }
        // FAT32 file sizes are u32; refuse offsets/writes past that (and the
        // u64 overflow case) instead of truncating the size field.
        let needed = offset
            .checked_add(data.len() as u64)
            .filter(|n| *n <= u32::MAX as u64)
            .ok_or(Error::NoSpace)?;
        let chain = self.ensure_chain(first, needed)?;
        if offset > size {
            self.zero_range(&chain, size, offset)?; // a write past EOF leaves zeros
        }
        let ss = self.dev.sector_size() as usize;
        let cb = ss * self.bpb.sectors_per_cluster as usize;
        let skip = (offset as usize) / cb;
        let mut done = 0usize;
        for &c in chain.iter().skip(skip) {
            if done >= data.len() {
                break;
            }
            let start_in_cluster = if done == 0 { (offset as usize) % cb } else { 0 };
            let n = (cb - start_in_cluster).min(data.len() - done);
            let mut buf = alloc::vec![0u8; cb];
            self.read_cluster(c, &mut buf)?;
            buf[start_in_cluster..start_in_cluster + n].copy_from_slice(&data[done..done + n]);
            self.write_sector_at(self.bpb.cluster_to_sector(c), &buf)?;
            done += n;
        }
        let new_size = if needed > size { needed } else { size };
        if needed > size && persist {
            self.update_entry(dir, name, first, needed as u32)?;
        }
        Ok((done, first, new_size))
    }

    /// Create a directory (with "." and ".." entries).
    pub fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        let (parent, name) = Self::split_parent(path);
        let parent_cluster = self.parent_cluster(&parent)?;
        if self.lookup(path).is_ok() {
            return Ok(());
        }
        let c = self.alloc_cluster()?;
        self.write_entry(
            parent_cluster,
            &name,
            &Self::entry_bytes(&name, ATTR_DIRECTORY, c, 0),
        )?;
        let dot = Self::entry_bytes(b".          ", ATTR_DIRECTORY, c, 0);
        // ".." points at the parent, but 0 when the parent is the root dir
        let parent_ref = if parent_cluster == self.bpb.root_cluster {
            0
        } else {
            parent_cluster
        };
        let dotdot = Self::entry_bytes(b"..         ", ATTR_DIRECTORY, parent_ref, 0);
        let ss = self.dev.sector_size() as usize;
        let spc = self.bpb.sectors_per_cluster as usize;
        let mut buf = alloc::vec![0u8; ss * spc];
        buf[0..DIR_ENTRY_SIZE].copy_from_slice(&dot);
        buf[DIR_ENTRY_SIZE..2 * DIR_ENTRY_SIZE].copy_from_slice(&dotdot);
        self.write_sector_at(self.bpb.cluster_to_sector(c), &buf)
    }

    /// Delete a file (or empty dir): mark the entry deleted, free its chain.
    pub fn unlink(&mut self, path: &str) -> Result<(), Error> {
        let e = self.lookup(path)?;
        self.mark_deleted(path)?;
        let e: crate::fs::DirEntry = e.into();
        self.free_entry(&e)
    }

    /// Mark the dir entry of `path` deleted WITHOUT freeing its cluster
    /// chain (unlink-while-open: the chain is freed by `free_entry` on
    /// the last close of an open handle). Still refuses non-empty dirs.
    pub fn mark_deleted(&mut self, path: &str) -> Result<(), Error> {
        let e = self.lookup(path)?;
        let (parent, name) = Self::split_parent(path);
        let dir = self.parent_cluster(&parent)?;
        if e.is_dir() && !self.read_dir(e.first_cluster)?.is_empty() {
            return Err(Error::Io); // dir not empty
        }
        let (c, off, exists) = self.dir_slot(dir, &name)?;
        if !exists {
            return Err(Error::NotFound);
        }
        let (sector, off) = self.slot_sector_off(c, off);
        let ss = self.dev.sector_size() as usize;
        let mut buf = alloc::vec![0u8; ss];
        self.read_at(sector, &mut buf)?;
        buf[off] = DIR_DELETED;
        self.write_sector_at(sector, &buf)
    }

    /// Free the cluster chain of an entry whose dir entry is already gone.
    pub fn free_entry(&mut self, entry: &crate::fs::DirEntry) -> Result<(), Error> {
        if entry.first_cluster >= 2 {
            self.free_chain(entry.first_cluster)?;
        }
        Ok(())
    }

    /// Write the cached FSInfo hints and flush the device.
    pub fn flush(&mut self) -> Result<(), Error> {
        let ss = self.dev.sector_size() as usize;
        let mut info = alloc::vec![0u8; ss];
        self.read_at(self.bpb.fs_info_sector as u64, &mut info)?;
        let free = self.free_clusters.to_le_bytes();
        info[FSINFO_FREE_OFF..FSINFO_FREE_OFF + 4].copy_from_slice(&free);
        let next = self.next_free.to_le_bytes();
        info[FSINFO_NEXT_OFF..FSINFO_NEXT_OFF + 4].copy_from_slice(&next);
        self.write_sector_at(self.bpb.fs_info_sector as u64, &info)?;
        self.dev.flush()
    }
}

impl From<DirEntry> for crate::fs::DirEntry {
    fn from(e: DirEntry) -> Self {
        crate::fs::DirEntry {
            name: e.display_name(),
            attr: e.attr,
            first_cluster: e.first_cluster,
            size: e.size as u64,
        }
    }
}

/// Generic FS ops over the path-based fat32 methods — this is the shape the
/// kernel bridge and the FUSE CLI consume; ext2 will implement the same trait.
impl<B: BlockDevice> crate::fs::FileSystem for Fat32<B> {
    fn lookup(&mut self, path: &str) -> Result<crate::fs::DirEntry, Error> {
        Ok(self.lookup(path)?.into())
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<crate::fs::DirEntry>, Error> {
        let cluster = if path == "/" {
            self.bpb.root_cluster
        } else {
            self.lookup(path)?.first_cluster
        };
        Ok(self
            .read_dir(cluster)?
            .into_iter()
            .map(Into::into)
            .collect())
    }
    fn read_file(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let e = self.lookup(path)?;
        self.read_file(&e, offset, buf)
    }
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize, Error> {
        self.write_at(path, offset, data)
    }
    fn create(&mut self, path: &str, attr: u8) -> Result<crate::fs::DirEntry, Error> {
        Ok(self.create(path, attr)?.into())
    }
    fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        self.mkdir(path)
    }
    fn unlink(&mut self, path: &str) -> Result<(), Error> {
        self.unlink(path)
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.flush()
    }
    fn open(&mut self, path: &str, create: bool, attr: u8) -> Result<crate::fs::FileHandle, Error> {
        if create {
            self.create(path, attr)?;
        }
        let e: crate::fs::DirEntry = self.lookup(path)?.into();
        let (parent, _) = Self::split_parent(path);
        Ok(crate::fs::FileHandle {
            name: e.name.clone(), // display name; to_short_name() re-derives 8.3
            entry: e,
            parent,
            path: path.to_string(),
            deleted: false,
        })
    }
    fn read_handle(
        &mut self,
        h: &crate::fs::FileHandle,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        if h.entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        self.read_entry(h.entry.first_cluster, h.entry.size, offset, buf)
    }
    fn write_handle(
        &mut self,
        h: &mut crate::fs::FileHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, Error> {
        if h.entry.is_dir() {
            return Err(Error::IsADirectory);
        }
        let dir = self.parent_cluster(&h.parent)?;
        let name = to_short_name(&h.name);
        // a handle unlinked while open has no live dir entry to update
        let (done, first, size) =
            self.write_impl(dir, &name, &h.entry, offset, data, !h.deleted)?;
        h.entry.first_cluster = first;
        h.entry.size = size;
        Ok(done)
    }
    fn stat_handle(&mut self, h: &crate::fs::FileHandle) -> Result<crate::fs::DirEntry, Error> {
        Ok(h.entry.clone())
    }
    fn truncate_handle(&mut self, h: &mut crate::fs::FileHandle, size: u64) -> Result<(), Error> {
        let dir = self.parent_cluster(&h.parent)?;
        let name = to_short_name(&h.name);
        let entry = h.entry.clone();
        // a handle unlinked while open has no live dir entry to update
        let (first, size) = self.truncate_impl(dir, &name, &entry, size, !h.deleted)?;
        h.entry.first_cluster = first;
        h.entry.size = size;
        Ok(())
    }
    fn close_handle(&mut self, h: crate::fs::FileHandle) -> Result<(), Error> {
        if h.deleted {
            self.free_entry(&h.entry)?; // deferred delete: free the chain now
        }
        Ok(())
    }
    fn mark_deleted(&mut self, path: &str) -> Result<(), Error> {
        self.mark_deleted(path)
    }
    fn free_entry(&mut self, entry: &crate::fs::DirEntry) -> Result<(), Error> {
        self.free_entry(entry)
    }
}

/// Convert a display name to an 8.3 short name (uppercased, space-padded).
pub fn to_short_name(name: &str) -> [u8; 11] {
    let mut out = [b' '; 11];
    let upper: Vec<u8> = name.bytes().map(|b| b.to_ascii_uppercase()).collect();
    let (base, ext) = match upper.iter().position(|&b| b == b'.') {
        Some(dot) => (&upper[..dot], &upper[dot + 1..]),
        None => (&upper[..], &[][..]),
    };
    let base = &base[..base.len().min(8)];
    let ext = &ext[..ext.len().min(3)];
    out[..base.len()].copy_from_slice(base);
    out[8..8 + ext.len()].copy_from_slice(ext);
    out
}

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
        if (crate::fat32::FAT32_MIN_CLUSTERS..0x0FFF_FFF5).contains(&clusters) {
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
    let clusters =
        (l.total_sectors - RESERVED_SECTORS as u32 - NUM_FATS as u32 * l.fat_size) / l.spc as u32;
    le32(&mut b, 0, 0x4161_5252);
    le32(&mut b, 484, 0x6141_7272);
    le32(&mut b, 488, clusters - 1); // free clusters (root dir uses one)
    le32(&mut b, 492, 3); // next free hint
    le16(&mut b, 510, BOOT_SIGNATURE);
    b
}

/// Format `dev` (capacity in 512-byte sectors) as an empty FAT32 volume.
pub fn mkfs<B: BlockDevice>(
    dev: &mut B,
    total_sectors: u32,
    label: &[u8; 11],
) -> Result<(), Error> {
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
    // Zero the whole FAT area (except sector 0 of each FAT, written above) so
    // reformatting a dirty image leaves no stale chain entries, plus the root
    // directory cluster so the volume reads as empty.
    let zero = vec![0u8; SECTOR];
    let fat_sectors = l.fat_size as u64;
    for fat in 0..NUM_FATS as u64 {
        let base = RESERVED_SECTORS as u64 + fat * fat_sectors;
        for s in 1..fat_sectors {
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
