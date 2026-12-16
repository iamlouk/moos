//! Free-list heap allocator over moosk mmap/munmap chunks — the
//! #[global_allocator] of moos-rs user ELFs (feature `user`).
//!
//! Blocks carry a 16-byte header directly before the returned pointer and
//! free blocks form one address-ordered singly-linked list; frees coalesce
//! with adjacent free neighbours in the same chunk. A chunk (one anonymous
//! mmap) whose bytes are all free again is munmap'd back to the kernel. A
//! futex lock (backend wait/wake, no busy-wait) makes it safe across user
//! threads sharing the address space. The Backend is a set of fn pointers
//! so host `cargo test` can run the same logic over std::alloc.

use alloc::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

#[cfg(feature = "user")]
use crate::syscall;

/// How the allocator maps/unmaps memory and parks on lock contention.
pub struct Backend {
    pub map: fn(usize) -> *mut u8,      // map `size` bytes (page multiple)
    pub unmap: fn(*mut u8, usize),      // release a whole chunk
    pub wait: fn(*mut u32, u32) -> i64, // futex_wait(word, expected)
    pub wake: fn(*mut u32, i64) -> i64, // futex_wake(word, n)
}

/// One block's header, directly before the returned pointer; while free,
/// `next` threads the address-ordered free list.
#[repr(C)]
struct Block {
    size: usize, // whole block incl. header, 16-byte multiple
    next: *mut Block,
}

const HEADER: usize = core::mem::size_of::<Block>();
/// Smallest useful split remainder: a header plus one 16-byte unit.
const MIN_BLOCK: usize = HEADER + 16;
/// Default chunk size for one mmap; larger allocations get their own map.
const CHUNK: usize = 256 * 1024;
/// Hard bound on live chunks: the 256 MiB mmap window / CHUNK.
const MAX_CHUNKS: usize = 1024;

#[derive(Clone, Copy)]
struct Chunk {
    base: *mut u8,
    size: usize, // page multiple
    free: usize, // bytes not currently allocated (== size => releasable)
}

impl Chunk {
    const EMPTY: Chunk = Chunk {
        base: ptr::null_mut(),
        size: 0,
        free: 0,
    };
}

struct Inner {
    head: *mut Block,
    chunks: [Chunk; MAX_CHUNKS], // sorted by base
    nchunks: usize,
}

pub struct FreeList {
    word: AtomicU32,
    backend: Backend,
    inner: UnsafeCell<Inner>,
}

unsafe impl Sync for FreeList {}

struct Guard<'a> {
    f: &'a FreeList,
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.f.word.store(0, Ordering::Release);
        (self.f.backend.wake)(self.f.word_ptr(), 1);
    }
}

impl FreeList {
    pub const fn new(backend: Backend) -> Self {
        FreeList {
            word: AtomicU32::new(0),
            backend,
            inner: UnsafeCell::new(Inner {
                head: ptr::null_mut(),
                chunks: [Chunk::EMPTY; MAX_CHUNKS],
                nchunks: 0,
            }),
        }
    }

    fn word_ptr(&self) -> *mut u32 {
        &self.word as *const AtomicU32 as *mut u32
    }

    fn lock(&self) -> Guard<'_> {
        loop {
            if self
                .word
                .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return Guard { f: self };
            }
            // Contended: sleep in the kernel until the word may have changed
            // (futex_wait rechecks *word == expected at enqueue: no lost wakeup).
            let _ = (self.backend.wait)(self.word_ptr(), 1);
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Inner, &Backend) -> R) -> R {
        let _g = self.lock();
        let inner = unsafe { &mut *self.inner.get() };
        f(inner, &self.backend)
    }

    /// Index of the chunk containing `addr`, via the base-sorted table.
    fn chunk_of(inner: &Inner, addr: *const u8) -> Option<usize> {
        let mut lo = 0;
        let mut hi = inner.nchunks;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if inner.chunks[mid].base <= addr as *mut u8 {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == 0 {
            return None;
        }
        let i = lo - 1;
        let c = &inner.chunks[i];
        if (addr as usize) < c.base as usize + c.size {
            Some(i)
        } else {
            None
        }
    }

    /// Insert blk (size bytes) into the address-ordered free list, coalescing
    /// with adjacent free neighbours IN THE SAME CHUNK only (chunks are
    /// VA-contiguous, but each is released individually). Does not touch the
    /// chunk free counters — callers account for the bytes themselves.
    fn insert_free(inner: &mut Inner, blk: *mut Block, mut size: usize) {
        let ci = Self::chunk_of(inner, blk as *const u8).expect("free outside any chunk");
        let mut prev: *mut Block = ptr::null_mut();
        let mut cur = inner.head;
        unsafe {
            while !cur.is_null() && (cur as usize) < (blk as usize) {
                prev = cur;
                cur = (*cur).next;
            }
            // cur = first free block past blk
            if !cur.is_null()
                && (blk as usize) + size == cur as usize
                && Self::chunk_of(inner, cur as *const u8) == Some(ci)
            {
                size += (*cur).size;
                (*blk).next = (*cur).next;
            } else {
                (*blk).next = cur;
            }
            if !prev.is_null()
                && (prev as usize) + (*prev).size == blk as usize
                && Self::chunk_of(inner, prev as *const u8) == Some(ci)
            {
                (*prev).size += size;
                (*prev).next = (*blk).next;
            } else {
                (*blk).size = size;
                if prev.is_null() {
                    inner.head = blk;
                } else {
                    (*prev).next = blk;
                }
            }
        }
    }

    /// A fully-free chunk leaves the free list and goes back to the kernel.
    fn release_chunk(inner: &mut Inner, backend: &Backend, ci: usize) {
        let c = inner.chunks[ci];
        let mut prev: *mut Block = ptr::null_mut();
        let mut cur = inner.head;
        unsafe {
            while !cur.is_null() && cur as *mut u8 != c.base {
                prev = cur;
                cur = (*cur).next;
            }
            assert!(
                !cur.is_null() && (*cur).size == c.size,
                "fully-free chunk is not one block"
            );
            if prev.is_null() {
                inner.head = (*cur).next;
            } else {
                (*prev).next = (*cur).next;
            }
        }
        (backend.unmap)(c.base, c.size);
        for i in ci..inner.nchunks - 1 {
            inner.chunks[i] = inner.chunks[i + 1];
        }
        inner.nchunks -= 1;
    }

    fn push_chunk(inner: &mut Inner, base: *mut u8, size: usize) {
        assert!(inner.nchunks < MAX_CHUNKS, "mmap chunk table full");
        let mut i = inner.nchunks;
        while i > 0 && inner.chunks[i - 1].base > base {
            inner.chunks[i] = inner.chunks[i - 1];
            i -= 1;
        }
        inner.chunks[i] = Chunk {
            base,
            size,
            free: size,
        };
        inner.nchunks += 1;
    }

    /// Take a block of at least `need` bytes: first fit in the free list
    /// (splitting the tail), else map a new chunk. The taken bytes leave
    /// the chunk's free count; split tails stay counted as free.
    fn take(inner: &mut Inner, backend: &Backend, need: usize) -> *mut Block {
        let mut prev: *mut Block = ptr::null_mut();
        let mut cur = inner.head;
        unsafe {
            while !cur.is_null() {
                if (*cur).size >= need {
                    if prev.is_null() {
                        inner.head = (*cur).next;
                    } else {
                        (*prev).next = (*cur).next;
                    }
                    let rem = (*cur).size - need;
                    if rem >= MIN_BLOCK {
                        (*cur).size = need;
                        let tail = (cur as *mut u8).add(need) as *mut Block;
                        (*tail).size = rem;
                        (*tail).next = ptr::null_mut();
                        Self::insert_free(inner, tail, rem);
                    }
                    let ci =
                        Self::chunk_of(inner, cur as *const u8).expect("take outside any chunk");
                    inner.chunks[ci].free -= (*cur).size;
                    return cur;
                }
                prev = cur;
                cur = (*cur).next;
            }
        }
        let chunk_size = CHUNK.max(need.next_multiple_of(4096));
        let base = (backend.map)(chunk_size);
        if base.is_null() {
            return ptr::null_mut();
        }
        Self::push_chunk(inner, base, chunk_size);
        let blk = base as *mut Block;
        unsafe {
            (*blk).size = chunk_size;
            (*blk).next = ptr::null_mut();
            let rem = chunk_size - need;
            if rem >= MIN_BLOCK {
                (*blk).size = need;
                let tail = base.add(need) as *mut Block;
                (*tail).size = rem;
                (*tail).next = ptr::null_mut();
                Self::insert_free(inner, tail, rem);
            }
            let ci = Self::chunk_of(inner, blk as *const u8).expect("take outside any chunk");
            inner.chunks[ci].free -= (*blk).size;
        }
        blk
    }

    fn do_alloc(inner: &mut Inner, backend: &Backend, size: usize, align: usize) -> *mut u8 {
        let data = size.max(1).next_multiple_of(16);
        if align <= HEADER {
            let b = Self::take(inner, backend, HEADER + data);
            if b.is_null() {
                return ptr::null_mut();
            }
            return unsafe { (b as *mut u8).add(HEADER) };
        }
        // Over-allocate so the data pointer can be aligned up. Two align
        // steps of slack: one for the gap in front of the aligned pointer,
        // one more when that gap is too small to hold a block of its own.
        // Anything not handed out goes back on the free list (or is absorbed
        // into the block), so a freed aligned allocation always takes its
        // chunk back to free == size and the chunk is released.
        let b = Self::take(inner, backend, HEADER + data + 2 * align);
        if b.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            let taken = (*b).size;
            let mut p = ((b as usize) + HEADER).next_multiple_of(align);
            let mut front = p - HEADER - (b as usize);
            if front != 0 && front < MIN_BLOCK {
                p += align;
                front += align;
            }
            let hdr = (p - HEADER) as *mut Block;
            let ci = Self::chunk_of(inner, b as *const u8).expect("alloc outside any chunk");
            let tail_off = (hdr as *mut u8).add(HEADER + data) as usize - (b as usize);
            assert!(tail_off <= taken, "aligned block overran the chunk");
            let tail_space = taken - tail_off;
            let mut alloc_size = taken - front;
            if tail_space >= MIN_BLOCK {
                let tail = (hdr as *mut u8).add(HEADER + data) as *mut Block;
                (*tail).size = tail_space;
                Self::insert_free(inner, tail, tail_space);
                inner.chunks[ci].free += tail_space;
                alloc_size = HEADER + data;
            }
            (*hdr).size = alloc_size;
            (*hdr).next = ptr::null_mut();
            if front > 0 {
                Self::insert_free(inner, b, front);
                inner.chunks[ci].free += front;
            }
            p as *mut u8
        }
    }

    fn do_free(inner: &mut Inner, backend: &Backend, p: *mut u8) {
        let hdr = unsafe { (p as *mut Block).sub(1) };
        let size = unsafe { (*hdr).size };
        let ci = Self::chunk_of(inner, hdr as *const u8).expect("free outside any chunk");
        inner.chunks[ci].free += size;
        Self::insert_free(inner, hdr, size);
        if inner.chunks[ci].free == inner.chunks[ci].size {
            Self::release_chunk(inner, backend, ci);
        }
    }

    #[cfg(test)]
    fn chunk_count(&self) -> usize {
        self.with(|inner, _| inner.nchunks)
    }
}

unsafe impl GlobalAlloc for FreeList {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        self.with(|inner, backend| Self::do_alloc(inner, backend, l.size(), l.align()))
    }

    unsafe fn dealloc(&self, p: *mut u8, _l: Layout) {
        if p.is_null() {
            return;
        }
        self.with(|inner, backend| Self::do_free(inner, backend, p));
    }
}

#[cfg(feature = "user")]
fn sys_map(size: usize) -> *mut u8 {
    syscall::mmap(
        size,
        syscall::PROT_READ | syscall::PROT_WRITE,
        syscall::MAP_ANON,
    )
    .unwrap_or(ptr::null_mut())
}

#[cfg(feature = "user")]
fn sys_unmap(base: *mut u8, size: usize) {
    let _ = syscall::munmap(base, size);
}

#[cfg(feature = "user")]
fn sys_wait(word: *mut u32, expected: u32) -> i64 {
    syscall::raw_futex_wait(word, expected, 0)
}

#[cfg(feature = "user")]
fn sys_wake(word: *mut u32, n: i64) -> i64 {
    syscall::raw_futex_wake(word, n)
}

/// The moosk backend: anonymous mmap chunks, munmap on release, futex lock.
#[cfg(feature = "user")]
pub const SYS_BACKEND: Backend = Backend {
    map: sys_map,
    unmap: sys_unmap,
    wait: sys_wait,
    wake: sys_wake,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{alloc as std_alloc, dealloc as std_dealloc, Layout as StdLayout};
    use std::vec::Vec;

    thread_local! {
        // (is_unmap, addr, size) transfer log, per test thread
        static XFERS: core::cell::RefCell<Vec<(bool, usize, usize)>> =
            const { core::cell::RefCell::new(Vec::new()) };
    }

    fn t_map(size: usize) -> *mut u8 {
        let p = unsafe { std_alloc(StdLayout::from_size_align(size, 4096).unwrap()) };
        XFERS.with(|x| x.borrow_mut().push((false, p as usize, size)));
        p
    }

    fn t_unmap(base: *mut u8, size: usize) {
        XFERS.with(|x| x.borrow_mut().push((true, base as usize, size)));
        unsafe { std_dealloc(base, StdLayout::from_size_align(size, 4096).unwrap()) }
    }

    // Tests are single-threaded per allocator, so the lock never contends;
    // EAGAIN makes the (never taken) wait path just retry the CAS.
    fn t_wait(_w: *mut u32, _e: u32) -> i64 {
        -11
    }

    fn t_wake(_w: *mut u32, _n: i64) -> i64 {
        0
    }

    const TEST_BACKEND: Backend = Backend {
        map: t_map,
        unmap: t_unmap,
        wait: t_wait,
        wake: t_wake,
    };

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    /// Deterministic xorshift so the test is load-independent.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn alloc_free_cycles() {
        let a = FreeList::new(TEST_BACKEND);
        let mut rng = Rng(0x9e3779b97f4a7c15);
        let mut live: Vec<(*mut u8, usize)> = Vec::new();
        for _ in 0..300 {
            let size = 1 + (rng.next() as usize) % 5000;
            let p = unsafe { a.alloc(layout(size, 16)) };
            assert!(!p.is_null(), "alloc of {} failed", size);
            assert!((p as usize).is_multiple_of(16));
            unsafe { ptr::write_bytes(p, 0xAB, size) };
            // live ranges must stay disjoint (no overlap corruption)
            for &(q, qs) in &live {
                assert!(
                    p as usize + size <= q as usize || q as usize + qs <= p as usize,
                    "overlapping blocks"
                );
            }
            live.push((p, size));
            if live.len() > 25 && rng.next().is_multiple_of(2) {
                let i = (rng.next() as usize) % live.len();
                let (q, qs) = live.swap_remove(i);
                assert!(unsafe { ptr::read_volatile(q as *const u8) } == 0xAB);
                unsafe { a.dealloc(q, layout(qs, 16)) };
            }
        }
        for (q, qs) in live.drain(..) {
            unsafe { a.dealloc(q, layout(qs, 16)) };
        }
        // everything freed => every chunk released back via unmap
        assert_eq!(a.chunk_count(), 0, "chunks leaked");
        XFERS.with(|x| {
            let x = x.borrow();
            let mapped: usize = x.iter().filter(|e| !e.0).map(|e| e.2).sum();
            let unmapped: usize = x.iter().filter(|e| e.0).map(|e| e.2).sum();
            assert!(mapped >= CHUNK, "expected at least one chunk mapped");
            assert_eq!(mapped, unmapped, "map/unmap byte counts differ");
        });
    }

    #[test]
    fn coalescing_reuses_freed_space() {
        let a = FreeList::new(TEST_BACKEND);
        let l = layout(1024, 16);
        let p1 = unsafe { a.alloc(l) };
        let p2 = unsafe { a.alloc(l) };
        let p3 = unsafe { a.alloc(l) };
        assert_eq!(a.chunk_count(), 1);
        unsafe {
            a.dealloc(p1, l);
            a.dealloc(p2, l);
        }
        // p1+p2 coalesced: a 2032-byte block must fit without a new chunk
        let big = unsafe { a.alloc(layout(2032, 16)) };
        assert!(!big.is_null());
        assert_eq!(a.chunk_count(), 1, "coalescing failed, new chunk mapped");
        unsafe {
            a.dealloc(big, layout(2032, 16));
            a.dealloc(p3, l);
        }
        assert_eq!(a.chunk_count(), 0, "fully-free chunk not released");
    }

    /// A large-aligned allocation must be returned to the OS in full: the
    /// front gap and the tail remainder both go back on the free list, so the
    /// chunk hits free == size and is munmap'd.
    #[test]
    fn large_align_chunk_is_released() {
        for (size, align) in [(1, 32), (100, 32), (17, 64), (100, 4096), (5000, 64)] {
            let a = FreeList::new(TEST_BACKEND);
            let l = layout(size, align);
            let p = unsafe { a.alloc(l) };
            assert!(!p.is_null(), "alloc({}, {}) failed", size, align);
            assert!(
                (p as usize).is_multiple_of(align),
                "align {} not honored",
                align
            );
            assert_eq!(a.chunk_count(), 1);
            unsafe {
                ptr::write_bytes(p, 0x5A, size);
                a.dealloc(p, l);
            }
            assert_eq!(
                a.chunk_count(),
                0,
                "align {} size {}: fully-free chunk not released",
                align,
                size
            );
        }
    }

    #[test]
    fn large_align_and_big_alloc() {
        let a = FreeList::new(TEST_BACKEND);
        let p = unsafe { a.alloc(layout(100, 4096)) };
        assert!(!p.is_null());
        assert!(
            (p as usize).is_multiple_of(4096),
            "4096-alignment not honored"
        );
        unsafe {
            ptr::write_bytes(p, 1, 100);
            a.dealloc(p, layout(100, 4096));
        }
        // an alloc bigger than CHUNK gets its own chunk, released on free
        let q = unsafe { a.alloc(layout(1024 * 1024, 16)) };
        assert!(!q.is_null());
        assert_eq!(a.chunk_count(), 1);
        unsafe { a.dealloc(q, layout(1024 * 1024, 16)) };
        assert_eq!(a.chunk_count(), 0);
    }

    #[test]
    fn threads_share_the_heap() {
        let a: &'static FreeList = Box::leak(Box::new(FreeList::new(TEST_BACKEND)));
        let shared = a;
        let mut hs = Vec::new();
        for _ in 0..4 {
            hs.push(std::thread::spawn(move || {
                let mut rng = Rng(0xdeadbeefcafe);
                let mut live = Vec::new();
                for _ in 0..100 {
                    let size = 1 + (rng.next() as usize) % 2000;
                    let p = unsafe { shared.alloc(layout(size, 16)) };
                    assert!(!p.is_null());
                    unsafe { ptr::write_bytes(p, 0xCD, size) };
                    live.push((p, size));
                    if live.len() > 10 {
                        let (q, qs) = live.pop().unwrap();
                        unsafe { shared.dealloc(q, layout(qs, 16)) };
                    }
                }
                for (q, qs) in live {
                    unsafe { shared.dealloc(q, layout(qs, 16)) };
                }
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        assert_eq!(a.chunk_count(), 0);
    }
}
