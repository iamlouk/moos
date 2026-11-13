// moosk::hmap — closed addressing, occupancy bitset, Algorithm R deletion.
//
// This file is the test: lit compiles it for the host and runs it, so the
// header gets real asserts instead of a guest round trip. The cases below
// are the ones a linear-probe map gets wrong — erase from the middle of a
// probe run, erase the last entry of a run, reinsert into a freed slot,
// growth across a rehash, and clear().
//
// RUN: %{hostcxx} %{hostcxxflags} -I %{mooskinc} %s -o %t
// RUN: %t
#include "moosk.hh"

#include <cassert>
#include <cstdio>

namespace {

// Keys are base-26 spellings of the index, inserted in a scrambled order:
// a plain 0..N-1 order would give every key a distinct home slot and never
// build a probe run, which is exactly what the deletion algorithm has to
// cope with.
constexpr unsigned N = 600;

moosk::string key_of(unsigned i) {
  char buf[16];
  unsigned n = 0, v = i;
  do {
    buf[n++] = (char)('a' + v % 26);
    v /= 26;
  } while (v);
  return moosk::string(buf, n);
}

void scrambled_order(unsigned *order) {
  for (unsigned i = 0; i < N; i++)
    order[i] = i;
  unsigned seed = 12345;
  for (unsigned i = N; i > 1; i--) {
    seed = seed * 1103515245u + 12345u;
    unsigned j = (seed >> 8) % i;
    unsigned t = order[i - 1];
    order[i - 1] = order[j];
    order[j] = t;
  }
}

void test_insert_and_find() {
  moosk::hmap<moosk::string, unsigned> m;
  unsigned order[N];
  scrambled_order(order);

  for (unsigned i = 0; i < N; i++)
    m.insert(key_of(order[i]), order[i]);
  assert(m.size() == N);
  assert(!m.empty());

  for (unsigned i = 0; i < N; i++) {
    const unsigned *v = m.find(key_of(i));
    assert(v && *v == i);
    assert(m.contains(key_of(i)));
  }
  assert(m.find(moosk::string("not-there")) == nullptr);
  assert(!m.contains(moosk::string("not-there")));

  // insert must not overwrite an existing key
  m.insert(key_of(7), 999);
  assert(*m.find(key_of(7)) == 7);
  assert(m.size() == N);

  // emplace and operator[] do overwrite
  m.emplace(key_of(7), 999);
  assert(*m.find(key_of(7)) == 999);
  m[key_of(7)] = 7;
  assert(*m.find(key_of(7)) == 7);
  assert(m.size() == N);
}

void test_erase() {
  moosk::hmap<moosk::string, unsigned> m;
  unsigned order[N];
  scrambled_order(order);
  for (unsigned i = 0; i < N; i++)
    m.insert(key_of(order[i]), order[i]);

  // erase every other key: the freed slots land in the middle of live
  // probe runs, which is where a broken backward shift shows up
  for (unsigned i = 0; i < N; i += 2)
    assert(m.erase(key_of(i)));
  assert(m.size() == N / 2);

  for (unsigned i = 0; i < N; i++) {
    const unsigned *v = m.find(key_of(i));
    bool want = (i % 2) != 0;
    assert(want == (v != nullptr));
    if (v)
      assert(*v == i);
  }

  // erasing an absent key must not disturb anything
  assert(!m.erase(key_of(0)));
  assert(!m.erase(moosk::string("not-there")));
  assert(m.size() == N / 2);

  // reinsert the erased half into the freed slots
  for (unsigned i = 0; i < N; i += 2)
    m.insert(key_of(i), i);
  assert(m.size() == N);
  for (unsigned i = 0; i < N; i++) {
    const unsigned *v = m.find(key_of(i));
    assert(v && *v == i);
  }

  // drain in scrambled order, so the shift runs in every direction
  for (unsigned i = 0; i < N; i++)
    assert(m.erase(key_of(order[i])));
  assert(m.empty());
  assert(m.size() == 0);
  for (unsigned i = 0; i < N; i++)
    assert(m.find(key_of(i)) == nullptr);
}

void test_foreach() {
  moosk::hmap<moosk::string, unsigned> m;
  for (unsigned i = 0; i < N; i++)
    m.insert(key_of(i), i);

  unsigned seen = 0, sum = 0;
  m.foreach ([&](const moosk::string &, unsigned v) {
    seen++;
    sum += v;
    return true;
  });
  assert(seen == N);
  assert(sum == N * (N - 1) / 2);

  // returning false stops the walk early
  unsigned visited = 0;
  m.foreach ([&](const moosk::string &, unsigned) {
    visited++;
    return visited < 10;
  });
  assert(visited == 10);

  // the const overload sees the same entries
  const moosk::hmap<moosk::string, unsigned> &cm = m;
  unsigned cseen = 0;
  cm.foreach ([&](const moosk::string &, unsigned) {
    cseen++;
    return true;
  });
  assert(cseen == N);
}

void test_clear_and_reuse() {
  moosk::hmap<moosk::string, unsigned> m;
  for (unsigned i = 0; i < N; i++)
    m.insert(key_of(i), i);

  unsigned cap = m.capacity();
  m.clear();
  assert(m.empty());
  assert(m.size() == 0);
  assert(m.capacity() == cap); // clear keeps the allocation
  assert(m.find(key_of(3)) == nullptr);

  // and the map is usable again afterwards
  m.insert(key_of(3), 3);
  assert(m.size() == 1);
  assert(*m.find(key_of(3)) == 3);
  for (unsigned i = 0; i < N; i++)
    m.insert(key_of(i), i);
  assert(m.size() == N);
  for (unsigned i = 0; i < N; i++)
    assert(*m.find(key_of(i)) == i);
}

void test_capacity_and_reserve() {
  using map_t = moosk::hmap<unsigned, unsigned>;
  map_t m;
  // capacity is a power of two, so the mask trick is valid
  assert((m.capacity() & (m.capacity() - 1)) == 0);
  assert(m.capacity() >= map_t::MIN_CAP);

  m.reserve(1000);
  unsigned cap = m.capacity();
  assert(cap >= 1000);
  assert((cap & (cap - 1)) == 0);

  // reserve must not rehash again while filling up to the reserved size
  for (unsigned i = 0; i < 1000; i++)
    m.insert(i, i * 2);
  assert(m.capacity() == cap);
  assert(m.size() == 1000);
  for (unsigned i = 0; i < 1000; i++)
    assert(*m.find(i) == i * 2);

  // growth keeps every entry
  for (unsigned i = 1000; i < 5000; i++)
    m.insert(i, i * 2);
  assert(m.size() == 5000);
  for (unsigned i = 0; i < 5000; i++)
    assert(*m.find(i) == i * 2);
}

void test_move() {
  moosk::hmap<moosk::string, unsigned> a;
  for (unsigned i = 0; i < 100; i++)
    a.insert(key_of(i), i);

  moosk::hmap<moosk::string, unsigned> b(moosk::move(a));
  assert(b.size() == 100);
  for (unsigned i = 0; i < 100; i++)
    assert(*b.find(key_of(i)) == i);

  moosk::hmap<moosk::string, unsigned> c;
  c.insert(moosk::string("stale"), 1);
  c = moosk::move(b);
  assert(c.size() == 100);
  assert(c.find(moosk::string("stale")) == nullptr);
  for (unsigned i = 0; i < 100; i++)
    assert(*c.find(key_of(i)) == i);
}

// A key type with no spare bit pattern: the occupancy bitset is what makes
// this work, since there is no sentinel value to mark an empty slot with.
struct dense_key {
  unsigned lo = 0, hi = 0;
  bool operator==(const dense_key &o) const { return lo == o.lo && hi == o.hi; }
};

} // namespace

namespace moosk {
template <> hash_t hash(const dense_key &k) { return hash(k.lo) ^ hash(k.hi); }
} // namespace moosk

namespace {

void test_key_without_spare_bits() {
  moosk::hmap<dense_key, unsigned> m;
  for (unsigned i = 0; i < 500; i++) {
    dense_key k;
    k.lo = i;
    k.hi = ~i;
    m.insert(k, i);
  }
  assert(m.size() == 500);
  for (unsigned i = 0; i < 500; i++) {
    dense_key k;
    k.lo = i;
    k.hi = ~i;
    assert(*m.find(k) == i);
  }
  for (unsigned i = 0; i < 500; i += 3) {
    dense_key k;
    k.lo = i;
    k.hi = ~i;
    assert(m.erase(k));
  }
  for (unsigned i = 0; i < 500; i++) {
    dense_key k;
    k.lo = i;
    k.hi = ~i;
    const unsigned *v = m.find(k);
    assert(((i % 3) != 0) == (v != nullptr));
  }
}

} // namespace

int main() {
  test_insert_and_find();
  test_erase();
  test_foreach();
  test_clear_and_reuse();
  test_capacity_and_reserve();
  test_move();
  test_key_without_spare_bits();
  std::printf("hmap: ok\n");
  return 0;
}
