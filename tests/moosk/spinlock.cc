// moosk::spinlock tripwires — recursive acquire by the holder and unlock
// by a non-holder must be loud failures (moosk_lock_violation), never a
// silent self-deadlock or a flag cleared under the holder's feet.
//
// This file is the test: lit compiles it for the host and runs it. The
// tripwire hooks are defined HERE (strong, overriding the weak defaults):
// the violation hook records and longjmps back (spinlock::lock is noexcept,
// so the hook cannot throw), and the owner token is a mutable test global
// so "another context" can be simulated.
//
// RUN: %{hostcxx} %{hostcxxflags} -I %{mooskinc} %s -o %t
// RUN: %t
#include "moosk.hh"

#include <cassert>
#include <csetjmp>
#include <cstdio>

namespace {

const void *g_owner = nullptr; // the "current context" token
unsigned g_violations = 0;
const char *g_last_what = nullptr;
std::jmp_buf g_jmp;

} // namespace

const void *moosk_spinlock_owner(void) { return g_owner; }

[[noreturn]] void moosk_lock_violation(const char *what, const void *) {
  g_violations++;
  g_last_what = what;
  std::longjmp(g_jmp, 1);
}

/* host has no irqs to mask: the "saved state" is just a value the test drives
 */
unsigned long g_ie = 0;
unsigned long moosk_irq_save(void) { return g_ie; }
void moosk_irq_restore(unsigned long ie) { g_ie = ie; }
/* host spin loops need no relax hint either */
void moosk_cpu_relax(void) {}

/* run fn(); returns true if it tripped a violation, false if it returned */
template <typename F> static bool trips(F fn) {
  if (setjmp(g_jmp) == 0) {
    fn();
    return false;
  }
  return true;
}

int main() {
  moosk::spinlock l;
  const void *me = &g_owner;
  g_owner = me;

  // normal lock/unlock: no violation, lock is free again
  l.lock();
  assert(l.held);
  l.unlock();
  assert(!l.held);
  assert(g_violations == 0);

  // try_lock records the owner too, and unlock by that owner is fine
  assert(l.try_lock());
  l.unlock();
  assert(g_violations == 0);

  // recursive acquire by the holder: loud, before any spinning
  l.lock();
  assert(trips([&] { l.lock(); }));
  assert(g_violations == 1 && g_last_what[0] == 'r');
  l.unlock();

  // unlock by a different context while held: loud (lock stays held)
  l.lock();
  g_owner = (const void *)&l; // "someone else"
  assert(trips([&] { l.unlock(); }));
  assert(g_violations == 2 && g_last_what[0] == 'u' && l.held);
  g_owner = me;
  l.unlock(); // held by us: fine, clears
  assert(!l.held && g_violations == 2);

  // unlock of a free lock: loud
  assert(trips([&] { l.unlock(); }));
  assert(g_violations == 3 && g_last_what[0] == 'u');

  // a FAILED acquire must not publish the waiter's irq state: the holder's
  // unlock restores what the holder saved (a waiter that wrote it would make
  // the holder re-enable irqs inside its critical section)
  g_ie = 0x3c0; // holder: irqs already off
  l.lock();
  assert(l.ie == 0x3c0);
  g_ie = 0x000; // waiter: irqs enabled
  assert(!l.try_lock());
  assert(l.ie == 0x3c0 && g_violations == 3);
  l.unlock();
  assert(g_ie == 0x3c0);
  g_ie = 0;

  // guard<> RAII drives the same paths without tripping
  {
    moosk::guard<moosk::spinlock> g(&l);
    assert(l.held);
  }
  assert(!l.held && g_violations == 3);

  std::puts("spinlock: ok");
  return 0;
}
