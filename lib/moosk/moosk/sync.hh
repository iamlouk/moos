/* moosk userspace synchronization: mutex + condition variable built on
 * the futex syscalls (moosk_futex_wait/wake). Single address space per
 * task today, so no cross-task futexes; these are for threads once
 * tasks can share a memory space (README: threads).
 *
 * All state is plain 32-bit words manipulated with atomics — no
 * NUL-terminated strings anywhere, per the house rule. */
#ifndef MOOSK_SYNC_H
#define MOOSK_SYNC_H

#include <stdint.h>

#include "moosk/moosk.hh" /* MOOSK_EAGAIN */
#include "moosk/syscall.hh"

namespace moosk {

/* Futex-based mutex (state: 0 = free, 1 = held, 2 = held with waiters).
 * lock() spins in the kernel only while the word says "held with
 * waiters"; the fast path is a single atomic exchange. */
struct Mutex {
  uint32_t state = 0;

  void lock() {
    /* fast path: uncontended claim */
    uint32_t c = __atomic_exchange_n(&state, 1, __ATOMIC_ACQUIRE);
    if (c == 0)
      return;
    lock_slow();
  }

  bool try_lock() {
    return __atomic_exchange_n(&state, 1, __ATOMIC_ACQUIRE) == 0;
  }

  void unlock() {
    /* 1 -> 0: no waiters, no wake needed. Anything else: there may be
     * waiters, mark contended and wake one. */
    uint32_t prev = __atomic_exchange_n(&state, 0, __ATOMIC_RELEASE);
    if (prev != 1)
      moosk_futex_wake(&state, 1);
  }

private:
  void lock_slow() {
    for (;;) {
      uint32_t c = __atomic_exchange_n(&state, 2, __ATOMIC_ACQUIRE);
      if (c == 0)
        return; /* we hold it */
      /* sleep while the word says "held with waiters"; the owner's
       * unlock changes the word before waking us, so a wake with a
       * changed word (EAGAIN) just means: retry */
      while (__atomic_load_n(&state, __ATOMIC_ACQUIRE) == 2)
        moosk_futex_wait(&state, 2, 0);
    }
  }
};

/* Condition variable on a futex sequence word. wait() must be called
 * with m held; it releases m, blocks until notified, and re-acquires m.
 * The notifier bumps seq BEFORE waking, so a waiter that is woken sees a
 * changed seq (EAGAIN) — and a notify that lands between the unlock and
 * the futex wait also shows up as a changed seq: no lost wakeups. */
struct Condvar {
  uint32_t seq = 0;    /* bumped by every notify */
  uint32_t nwait = 0;  /* waiters inside wait() (approximate) */

  void notify_one() {
    if (__atomic_load_n(&nwait, __ATOMIC_ACQUIRE) == 0)
      return;
    __atomic_add_fetch(&seq, 1, __ATOMIC_RELEASE);
    moosk_futex_wake(&seq, 1);
  }

  void notify_all() {
    if (__atomic_load_n(&nwait, __ATOMIC_ACQUIRE) == 0)
      return;
    __atomic_add_fetch(&seq, 1, __ATOMIC_RELEASE);
    moosk_futex_wake(&seq, -1);
  }

  void wait(Mutex &m) {
    __atomic_add_fetch(&nwait, 1, __ATOMIC_ACQUIRE);
    uint32_t s = __atomic_load_n(&seq, __ATOMIC_ACQUIRE);
    m.unlock();
    /* returns EAGAIN as soon as seq moved (notified) — which is also
     * what a spurious wake does; both are fine, we just stop sleeping */
    moosk_futex_wait(&seq, s, 0);
    __atomic_sub_fetch(&nwait, 1, __ATOMIC_RELEASE);
    m.lock();
  }
};

} /* namespace moosk */

#endif /* MOOSK_SYNC_H */
