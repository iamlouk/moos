//! Block device seam: the FS only ever talks to this trait. The kernel bridge
//! (lib/fs/kernel.rs, feature `kernel`) implements it over a versioned C ops
//! table; the userspace CLI implements it over a plain .img file.

use crate::Error;
use alloc::vec::Vec;

pub trait BlockDevice {
    fn sector_size(&self) -> u32;
    fn num_sectors(&self) -> u64;
    /// `buf.len()` must be a multiple of the sector size and in range.
    fn read_sectors(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error>;
    fn write_sectors(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error>;
    fn flush(&mut self) -> Result<(), Error>;
}

/// In-memory block device (ramdisk): the non-virtio backend for tests.
pub struct MemDisk {
    sector_size: u32,
    data: Vec<u8>,
}

impl MemDisk {
    pub fn new(num_sectors: u64, sector_size: u32) -> Self {
        MemDisk {
            sector_size,
            data: alloc::vec![0u8; num_sectors as usize * sector_size as usize],
        }
    }
}

impl BlockDevice for MemDisk {
    fn sector_size(&self) -> u32 {
        self.sector_size
    }
    fn num_sectors(&self) -> u64 {
        (self.data.len() / self.sector_size as usize) as u64
    }
    fn read_sectors(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        let ss = self.sector_size as u64;
        let range = lba
            .checked_mul(ss)
            .and_then(|s| s.checked_add(buf.len() as u64));
        match range {
            Some(end) if (buf.len() as u64).is_multiple_of(ss) && end <= self.data.len() as u64 => {
                let start = (end - buf.len() as u64) as usize;
                buf.copy_from_slice(&self.data[start..end as usize]);
                Ok(())
            }
            _ => Err(Error::Io),
        }
    }
    fn write_sectors(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        let ss = self.sector_size as u64;
        let range = lba
            .checked_mul(ss)
            .and_then(|s| s.checked_add(buf.len() as u64));
        match range {
            Some(end) if (buf.len() as u64).is_multiple_of(ss) && end <= self.data.len() as u64 => {
                let start = (end - buf.len() as u64) as usize;
                self.data[start..end as usize].copy_from_slice(buf);
                Ok(())
            }
            _ => Err(Error::Io),
        }
    }
    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memdisk_rejects_out_of_range_and_huge_lba() {
        let mut d = MemDisk::new(8, 512);
        let mut buf = [0u8; 512];
        assert!(d.read_sectors(8, &mut buf).is_err());
        assert!(d.read_sectors(u64::MAX, &mut buf).is_err());
        assert!(d.write_sectors(u64::MAX, &buf).is_err());
        // odd-length buffer is not whole sectors
        assert!(d.read_sectors(0, &mut [0u8; 100]).is_err());
        assert!(d.read_sectors(0, &mut buf).is_ok());
    }
}
