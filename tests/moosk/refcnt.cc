// moosk::refcnt / moosk::weakref — shared ownership and non-owning
// observation of the same allocation.
//
// This file is the test: lit compiles it for the host and runs it. Global
// operator new/delete are replaced so the test can prove the allocation is
// freed exactly once — a leak and a double free are both silent otherwise,
// and the weak-count protocol is precisely where they hide.
//
// RUN: %{hostcxx} %{hostcxxflags} -I %{mooskinc} %s -o %t
// RUN: %t
#include "moosk.hh"

#include <atomic>
#include <cassert>
#include <cstdio>
#include <cstdlib>
#include <thread>

namespace {

// atomic: the concurrent-release case frees from whichever thread wins
std::atomic<unsigned long> g_allocs{0};
std::atomic<unsigned long> g_frees{0};

// The concurrent case cannot use the global counters: std::thread allocates
// too. It watches one specific allocation instead, so "freed exactly once"
// is measured on the allocation under test and nothing else.
std::atomic<void *> g_watched{nullptr};
std::atomic<unsigned> g_watched_frees{0};

// Objects of this type count their own construction/destruction, so the
// test can tell "the object was destroyed" from "the allocation was freed".
std::atomic<unsigned long> g_constructed{0};
std::atomic<unsigned long> g_destroyed{0};

struct tracked {
  unsigned value = 0;

  tracked() { g_constructed++; }
  explicit tracked(unsigned v) : value(v) { g_constructed++; }
  ~tracked() { g_destroyed++; }
};

void reset_counters() {
  g_allocs.store(0);
  g_frees.store(0);
  g_constructed.store(0);
  g_destroyed.store(0);
}

// every allocation must have been freed, and every object destroyed
void assert_balanced() {
  assert(g_allocs == g_frees);
  assert(g_constructed == g_destroyed);
}

void test_refcnt_basics() {
  reset_counters();
  {
    moosk::refcnt<tracked> a(42u);
    assert(a.use_count() == 1);
    assert(a->value == 42);
    assert(g_constructed == 1);

    {
      moosk::refcnt<tracked> b(a);
      assert(a.use_count() == 2);
      assert(b.use_count() == 2);
      assert(b.get() == a.get());
      assert(g_constructed == 1); // shared, not copied
    }
    assert(a.use_count() == 1);

    moosk::refcnt<tracked> c;
    assert(!c);
    assert(c.use_count() == 0);
    c = a;
    assert(a.use_count() == 2);
    assert(c.get() == a.get());

    // move transfers the reference without touching the count
    moosk::refcnt<tracked> d(moosk::move(c));
    assert(!c);
    assert(d.get() == a.get());
    assert(a.use_count() == 2);
  }
  // the last release destroys the object and frees the allocation
  assert(g_destroyed == 1);
  assert_balanced();
}

void test_weakref_observes_after_strong_is_gone() {
  reset_counters();
  moosk::weakref<tracked> w;
  assert(!w);
  assert(w.get() == nullptr);
  assert(w.use_count() == 0);

  {
    moosk::refcnt<tracked> a(7u);
    w = moosk::weakref<tracked>(a);
    assert(w);
    assert(w.valid());
    assert(w.get() == a.get());
    assert(w.get()->value == 7);
    assert(w.use_count() == 1);
  }

  // the object is gone, but the allocation is still alive for the observer
  assert(g_destroyed == 1);
  assert(g_frees == 0);
  assert(!w);
  assert(!w.valid());
  assert(w.get() == nullptr);
  assert(w.use_count() == 0);

  // dropping the last weak handle frees the allocation
  w = moosk::weakref<tracked>();
  assert(g_frees == 1);
  assert_balanced();
}

void test_weakref_dies_first() {
  reset_counters();
  {
    moosk::refcnt<tracked> a(1u);
    {
      moosk::weakref<tracked> w(a);
      assert(w.valid());
      assert(a.use_count() == 1);
    }
    // the weak handle is gone; the strong reference still owns everything
    assert(g_frees == 0);
    assert(g_destroyed == 0);
    assert(a->value == 1);
  }
  assert(g_destroyed == 1);
  assert(g_frees == 1);
  assert_balanced();
}

void test_many_weakrefs() {
  reset_counters();
  moosk::weakref<tracked> w1, w2, w3;
  {
    moosk::refcnt<tracked> a(3u);
    w1 = moosk::weakref<tracked>(a);
    w2 = moosk::weakref<tracked>(a);
    w3 = moosk::weakref<tracked>(a);
    assert(w1.get() == w2.get());
    assert(w2.get() == w3.get());
    assert(w1.use_count() == 1);
  }
  // object destroyed, allocation kept alive by three weak handles
  assert(g_destroyed == 1);
  assert(g_frees == 0);
  assert(!w1 && !w2 && !w3);

  w1 = moosk::weakref<tracked>();
  assert(g_frees == 0);
  w2 = moosk::weakref<tracked>();
  assert(g_frees == 0);
  w3 = moosk::weakref<tracked>();
  assert(g_frees == 1); // exactly one free, on the last handle
  assert_balanced();
}

void test_weakref_move() {
  reset_counters();
  moosk::weakref<tracked> w;
  {
    moosk::refcnt<tracked> a(5u);
    moosk::weakref<tracked> tmp(a);
    w = moosk::move(tmp);
    assert(!tmp); // moved-from is empty
    assert(w.valid());
    assert(w.get()->value == 5);
  }
  assert(!w.valid());
  assert(g_frees == 0);
  w = moosk::weakref<tracked>();
  assert(g_frees == 1);
  assert_balanced();
}

// The protocol that used to be wrong: the strong count did not contribute
// to the weak count, so a strong release and a weak release could each see
// the other's counter at zero and both free the allocation. Single-threaded
// this is deterministic, so the test pins the invariant directly: the
// allocation is freed exactly once no matter which side goes first.
void test_free_happens_exactly_once() {
  // strong first, then weak
  reset_counters();
  {
    moosk::refcnt<tracked> a(1u);
    moosk::weakref<tracked> w(a);
    a = moosk::refcnt<tracked>();
    assert(g_destroyed == 1);
    assert(g_frees == 0);
    w = moosk::weakref<tracked>();
    assert(g_frees == 1);
  }
  assert_balanced();

  // weak first, then strong
  reset_counters();
  {
    moosk::refcnt<tracked> a(1u);
    moosk::weakref<tracked> w(a);
    w = moosk::weakref<tracked>();
    assert(g_frees == 0);
    a = moosk::refcnt<tracked>();
    assert(g_destroyed == 1);
    assert(g_frees == 1);
  }
  assert_balanced();
}

// The race the implicit weak count exists to prevent: a strong release and
// a weak release on two harts. Without the implicit count each side could
// observe the other's counter at zero and both free the allocation. With
// it, exactly one party can bring the weak count to zero, so this can only
// ever free once — the assertion holds on every iteration of correct code,
// so it is a race detector, not a flaky test.
void test_concurrent_release() {
  for (unsigned iter = 0; iter < 2000; iter++) {
    g_destroyed.store(0);
    {
      moosk::refcnt<tracked> a(iter);
      moosk::weakref<tracked> w(a);
      g_watched_frees.store(0);
      g_watched.store(a.a);
      // each thread touches only its own handle; the shared state is the
      // allocation's atomic counters
      std::thread strong([&] { a = moosk::refcnt<tracked>(); });
      std::thread weak([&] { w = moosk::weakref<tracked>(); });
      strong.join();
      weak.join();
    }
    assert(g_destroyed.load() == 1);
    assert(g_watched_frees.load() == 1);
    g_watched.store(nullptr);
  }
}

// A refcnt in a static (zero-initialised) object must be a valid empty
// reference: the constexpr default constructor makes zero-init legal, and
// -fno-c++-static-destructors means its destructor never runs.
moosk::refcnt<tracked> g_static_ref;

void test_static_refcnt_is_empty() {
  assert(!g_static_ref);
  assert(g_static_ref.use_count() == 0);
  assert(g_static_ref.get() == nullptr);
}

} // namespace

void *operator new(std::size_t n) {
  g_allocs++;
  void *p = std::malloc(n ? n : 1);
  if (!p)
    std::abort();
  return p;
}

void *operator new[](std::size_t n) {
  g_allocs++;
  void *p = std::malloc(n ? n : 1);
  if (!p)
    std::abort();
  return p;
}

void note_free(void *p) {
  if (!p)
    return;
  g_frees++;
  if (p == g_watched.load())
    g_watched_frees++;
}

void operator delete(void *p) noexcept {
  note_free(p);
  std::free(p);
}

void operator delete[](void *p) noexcept {
  note_free(p);
  std::free(p);
}

void operator delete(void *p, std::size_t) noexcept {
  note_free(p);
  std::free(p);
}

void operator delete[](void *p, std::size_t) noexcept {
  note_free(p);
  std::free(p);
}

int main() {
  test_refcnt_basics();
  test_weakref_observes_after_strong_is_gone();
  test_weakref_dies_first();
  test_many_weakrefs();
  test_weakref_move();
  test_free_happens_exactly_once();
  test_concurrent_release();
  test_static_refcnt_is_empty();
  std::printf("refcnt: ok\n");
  return 0;
}
