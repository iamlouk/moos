//! alloc-rs — exercises the moos-rs free-list allocator inside a real user
//! task: many alloc/free cycles with content verification, then one
//! over-chunk allocation that must be munmap'd back on drop.
//!   run /bin/<arch>/alloc-rs
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;
use moos_rs::syscall::{self, StrRef};

fn puts(s: &str) -> i64 {
    match syscall::write(1, s.as_bytes()) {
        Ok(_) => 0,
        Err(e) => e.code(),
    }
}

/// Deterministic xorshift so the run is load-independent.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

const CYCLES: usize = 200;
/// Above the allocator's 256 KiB chunk size: gets its own mmap chunk.
const BIG: usize = 1024 * 1024;

#[no_mangle]
extern "C" fn moos_rs_main(_argc: i64, _argv: *const StrRef) -> i64 {
    let mut rng = Rng(0x9e3779b97f4a7c15);
    // (buffer, fill byte) pairs; fill verifies no overlap corrupted data
    let mut live: Vec<(Vec<u8>, u8)> = Vec::new();
    for _ in 0..CYCLES {
        let n = 1 + (rng.next() as usize) % 64;
        for _ in 0..n {
            let size = 1 + (rng.next() as usize) % 4096;
            let fill = (rng.next() & 0xff) as u8;
            let mut v = Vec::with_capacity(size);
            v.resize(size, fill);
            live.push((v, fill));
        }
        // drop a deterministic subset; survivors must be intact
        let mut i = 0;
        while i < live.len() {
            if rng.next().is_multiple_of(3) {
                live.swap_remove(i);
            } else {
                i += 1;
            }
        }
        for (v, fill) in &live {
            assert!(v.iter().all(|&b| b == *fill), "heap corruption");
        }
    }
    for (v, fill) in live.drain(..) {
        assert!(v.iter().all(|&b| b == fill), "heap corruption");
    }
    puts(&format!("alloc-rs: {} alloc/free cycles ok\n", CYCLES));

    // one over-chunk allocation: own mmap chunk, munmap'd on drop
    let mut big = Vec::with_capacity(BIG);
    big.resize(BIG, 0x5a);
    assert!(big.iter().all(|&b| b == 0x5a), "big chunk corrupted");
    drop(big);
    puts("alloc-rs: over-chunk alloc freed (munmap)\n");

    // after all that, the small-alloc path must still work
    let s = format!("alloc-rs: post-free alloc ok ({} bytes)\n", CYCLES * 8);
    puts(&s);
    puts("alloc-rs: done\n");
    0
}
