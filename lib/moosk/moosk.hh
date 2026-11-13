#pragma once

#include "moosk/attrs.hh"
#include "moosk/string.hh" /* freestanding memcpy & friends (::memcpy) */

typedef unsigned long uint64_t;
typedef signed long int64_t;
typedef unsigned uint32_t;
typedef signed int32_t;
typedef unsigned short uint16_t;
typedef signed short int16_t;
typedef unsigned char uint8_t;
typedef signed char int8_t;

typedef uint64_t size_t;
typedef int64_t ssize_t;

namespace moosk {

void panic(const char *fmt, ...) __attribute__((noreturn));

#define assert(condition)                                                      \
  do {                                                                         \
    if (!(condition)) {                                                        \
      panic("assertion failed: %s (%s:%d)", #condition, __FILE__, __LINE__);   \
    }                                                                          \
  } while (0)

template <typename T> struct remove_reference {
  using type = T;
};
template <typename T> struct remove_reference<T &> {
  using type = T;
};
template <typename T> struct remove_reference<T &&> {
  using type = T;
};

template <typename T>
constexpr typename remove_reference<T>::type &&move(T &&arg) noexcept {
  return static_cast<typename remove_reference<T>::type &&>(arg);
}

template <typename T>
constexpr T &&forward(typename remove_reference<T>::type &arg) noexcept {
  return static_cast<T &&>(arg);
}

template <typename T>
constexpr T &&forward(typename remove_reference<T>::type &&arg) noexcept {
  return static_cast<T &&>(arg);
}

template <typename T> struct is_trivially_copyable {
  static constexpr bool value = __is_trivially_copyable(T);
};

template <typename T> struct is_trivially_destructible {
  static constexpr bool value = __is_trivially_destructible(T);
};

template <typename T> constexpr const T min(const T a, const T b) {
  return (b < a) ? b : a;
}

template <typename T> constexpr const T max(const T a, const T b) {
  return (a < b) ? b : a;
}

template <typename T> struct weakref;

template <typename T> struct refcnt {
  struct allocation {
    unsigned strong = 0;
    unsigned weak = 0;
    union {
      T object;
      char bytes[sizeof(T)];
    };

    template <typename... Args>
    allocation(Args &&...args) : strong(1), object(forward<Args>(args)...) {}
  };

  allocation *a = nullptr;

  void release() noexcept {
    if (a)
      if (a->strong -= 1; a->strong == 0) {
        a->object.~T();
        if (a->weak == 0) {
          delete a;
          a = nullptr;
        }
      }
  }

  constexpr refcnt() noexcept : a(nullptr) {}

  template <typename... Args>
  explicit refcnt(Args &&...args) : a(new allocation(forward<Args>(args)...)) {}

  refcnt(const refcnt &other) noexcept : a(other.a) {
    if (a)
      ++a->strong;
  }

  refcnt(refcnt &&other) noexcept : a(other.a) { other.a = nullptr; }

  refcnt &operator=(const refcnt &other) noexcept {
    if (this != &other) {
      release();
      a = other.a;
      if (a)
        ++a->strong;
    }
    return *this;
  }

  refcnt &operator=(refcnt &&other) noexcept {
    if (this != &other) {
      release();
      a = other.a;
      other.a = nullptr;
    }
    return *this;
  }

  ~refcnt() { release(); }

  T &operator*() const noexcept { return a->object; }
  T *operator->() const noexcept { return &a->object; }
  T *get() const noexcept { return a ? &a->object : nullptr; }
  unsigned use_count() const noexcept { return a ? a->strong : 0; }
  explicit operator bool() const noexcept { return a != nullptr; }
};

template <typename T> struct weakref {
  typename refcnt<T>::allocation *a = nullptr;

  void release() noexcept {
    if (a)
      if (a->weak -= 1; a->weak == 0 && a->strong == 0) {
        delete a;
        a = nullptr;
      }
  }

  weakref(const refcnt<T> &rc) : a(rc.a) {
    if (a)
      a->weak += 1;
  }

  ~weakref() { release(); }

  weakref(const weakref &other) = delete;
  weakref(weakref &&other) = delete;
  weakref &operator=(const weakref &other) = delete;
  weakref &operator=(weakref &&other) = delete;

  bool valid() const noexcept { return a && a->strong > 0; };
  T *get() const noexcept { return valid() ? &a->object : nullptr; }
  unsigned use_count() const noexcept { return a ? a->strong : 0; }
  explicit operator bool() const noexcept { return valid(); }
};

template <typename Sig> struct fn;
template <typename R, typename... Args> struct fn<R(Args...)> {
  static constexpr unsigned CAP = 2 * sizeof(void *);

  R (*invoke)(void *cap, Args...) = nullptr;
  alignas(sizeof(void *)) unsigned char cap[CAP] = {};

  fn() = default;

  template <typename F> fn(F f) {
    static_assert(sizeof(F) <= CAP,
                  "moosk::fn capture too large (max 2 pointers)");
    static_assert(is_trivially_copyable<F>::value &&
                      is_trivially_destructible<F>::value,
                  "moosk::fn captures must be trivially copyable/destructible");
    invoke = [](void *c, Args... a) -> R {
      return (*reinterpret_cast<F *>(c))(forward<Args>(a)...);
    };
    memcpy(cap, &f, sizeof(F));
  }

  R operator()(Args... a) const {
    return invoke((void *)cap, forward<Args>(a)...);
  }

  explicit operator bool() const noexcept { return invoke != nullptr; }
};

template <typename T1, typename T2> struct tuple2 {
  T1 t1 = {};
  T2 t2 = {};
  T1 &fir() { return t1; }
  T2 &sec() { return t2; }
  const T1 &fir() const { return t1; }
  const T2 &sec() const { return t2; }
};

template <typename T1, typename T2, typename T3> struct tuple3 {
  T1 t1 = {};
  T2 t2 = {};
  T3 t3 = {};
  T1 &fir() { return t1; }
  T2 &sec() { return t2; }
  T3 &tir() { return t3; }
  const T1 &fir() const { return t1; }
  const T2 &sec() const { return t2; }
  const T3 &tir() const { return t3; }
};

/* Test-and-set spinlock. Does NOT touch interrupt state: callers must
 * run with irqs disabled (kernel lock discipline) or use irq save/restore
 * around guard<spinlock>. MOOSK_LOCKABLE + the empty MOOSK_ACQUIRE()/
 * MOOSK_RELEASE() (= "this") on lock/unlock let clang -Wthread-safety
 * track it. try_lock is deliberately unannotated: try_capability cannot
 * take `this`. */
struct MOOSK_LOCKABLE spinlock {
  volatile unsigned char held = 0;

  void lock() noexcept MOOSK_ACQUIRE() {
    while (__atomic_test_and_set(&held, __ATOMIC_ACQUIRE))
      ;
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
  }
  void unlock() noexcept MOOSK_RELEASE() {
    __atomic_thread_fence(__ATOMIC_RELEASE);
    __atomic_clear(&held, __ATOMIC_RELEASE);
  }
  bool try_lock() noexcept {
    bool succ = !__atomic_test_and_set(&held, __ATOMIC_ACQUIRE);
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
    return succ;
  }
};

/* RAII lock guard: ctor acquires the pointed-to lock, dtor releases it
 * (scoped_lockable + empty MOOSK_RELEASE() releases what the ctor
 * acquired). Pointer, not reference: the analysis binds the ctor's
 * MOOSK_ACQUIRE(lock) argument expression. */
template <typename L> struct MOOSK_SCOPED_LOCKABLE guard {
  L *l;

  explicit guard(L *lock) noexcept MOOSK_ACQUIRE(lock) : l(lock) { l->lock(); }
  ~guard() MOOSK_RELEASE() { l->unlock(); }
  guard(const guard &) = delete;
  guard &operator=(const guard &) = delete;
};

template <typename T> struct view;
template <typename T> struct buf;

using strref = view<const char>;

struct string {
  static constexpr unsigned SSO_CAP =
      sizeof(char *) + sizeof(unsigned) + sizeof(unsigned) - 1;
  static constexpr unsigned ON_HEAP_MARKER = (1u << 31);

  // Bit 7 of the final byte (len) or Bit 31 of size distinguishes SSO vs Heap.
  union {
    struct {
      char buf[SSO_CAP];
      uint8_t len;
    } sso = {};
    struct {
      char *ptr;
      unsigned capacity;
      unsigned size;
    } heap;
  };

  static_assert(sizeof(sso) == sizeof(heap));

  bool is_sso() const noexcept {
    const unsigned char *bytes = (const unsigned char *)(this);
    return (bytes[SSO_CAP] & 0x80) == 0;
  }

  void destroy() noexcept {
    if (!is_sso() && heap.ptr)
      delete[] heap.ptr;
  }

  /* INVARIANT: size() < cap() always — one spare byte for c_str()'s NUL. */
  void init(const char *data, unsigned len) {
    if (len < SSO_CAP) {
      sso.len = uint8_t(len);
      if (len > 0 && data)
        memcpy(sso.buf, data, len);
      sso.buf[len] = '\0';
    } else {
      heap.size = len | ON_HEAP_MARKER;
      heap.capacity = len + 1;
      heap.ptr = new char[len + 1];
      if (len > 0 && data)
        memcpy(heap.ptr, data, len);
      heap.ptr[len] = '\0';
    }
  }

  constexpr string() noexcept {
    sso.len = 0;
    for (unsigned i = 0; i < SSO_CAP; ++i)
      sso.buf[i] = 0;
  }

  template <size_t N> string(const char (&arr)[N]) {
    static_assert(N > 0, "Array cannot be empty");
    constexpr size_t len = (arr[N - 1] == '\0') ? N - 1 : N;
    init(arr, len);
  }

  string(const char *data, unsigned len) { init(data, len); }

  string(const char *s) { init(s, s ? strlen(s) : 0); }

  string &operator=(const char *s) {
    destroy();
    init(s, s ? strlen(s) : 0);
    return *this;
  }

  /// NUL-terminated view for printf-style consumers. Allocation-free: init()
  /// and grow() always keep one spare byte, so this never reallocates (it is
  /// called from context-switch and panic paths).
  const char *c_str() noexcept {
    data()[size()] = '\0';
    return data();
  }

  string(const string &other) { init(other.data(), other.size()); }

  string(string &&other) noexcept {
    if (other.is_sso()) {
      sso.len = other.sso.len;
      memcpy(sso.buf, other.sso.buf, sso.len);
      other.sso.len = 0;
    } else {
      heap = other.heap;
      other.heap.ptr = nullptr;
    }
  }

  string &operator=(const string &other) {
    if (this != &other) {
      destroy();
      init(other.data(), other.size());
    }
    return *this;
  }

  string &operator=(string &&other) noexcept {
    if (this != &other) {
      destroy();
      if (other.is_sso()) {
        sso.len = other.sso.len;
        memcpy(sso.buf, other.sso.buf, sso.len);
        other.sso.len = 0;
      } else {
        heap = other.heap;
        other.sso.len = 0;
        other.heap.ptr = nullptr;
      }
    }
    return *this;
  }

  void grow(unsigned ncap) {
    unsigned csize = size();
    if (ncap < csize)
      ncap = csize;

    if (ncap < SSO_CAP) {
      if (!is_sso()) {
        char tmp[SSO_CAP];
        const char *old = heap.ptr;
        memcpy(tmp, old, csize);
        delete[] old;
        for (unsigned i = 0; i < csize; ++i)
          sso.buf[i] = tmp[i];
        sso.len = (unsigned char)(csize);
      }
    } else {
      char *newptr = new char[ncap + 1];
      memcpy(newptr, data(), csize);
      if (!is_sso())
        delete[] heap.ptr;
      heap.ptr = newptr;
      heap.size = csize | ON_HEAP_MARKER;
      heap.capacity = ncap + 1;
    }
  }

  ~string() { destroy(); }

  void clear() {
    destroy();
    sso.len = 0;
  }

  const char *data() const noexcept { return is_sso() ? sso.buf : heap.ptr; }
  char *data() noexcept { return is_sso() ? sso.buf : heap.ptr; }
  unsigned size() const noexcept {
    return is_sso() ? (sso.len & 0x7F) : (heap.size & ~ON_HEAP_MARKER);
  }
  unsigned cap() const noexcept { return is_sso() ? SSO_CAP : heap.capacity; }
  bool empty() const noexcept { return size() == 0; }

  void push(const char *src, unsigned len) {
    if (len == 0)
      return;

    unsigned csize = size(), nsize = csize + len;
    if (unsigned ccap = cap(); nsize >= ccap)
      grow(max(ccap * 2, nsize));

    char *dest = is_sso() ? sso.buf : heap.ptr;
    for (unsigned i = 0; i < len; ++i)
      dest[csize + i] = src[i];

    if (is_sso())
      sso.len = (unsigned char)(nsize);
    else
      heap.size = nsize | ON_HEAP_MARKER;
  }

  void push(char c) { push(&c, 1); }

  void push(const string &other) { push(other.data(), other.size()); }

  template <size_t N> void push(const char (&arr)[N]) noexcept {
    static_assert(N > 0, "Array cannot be empty");
    constexpr size_t len = (arr[N - 1] == '\0') ? N - 1 : N;
    push(arr, len);
  }

  strref slice(unsigned from, unsigned to) const noexcept;
  strref slice(unsigned from) const noexcept;
  strref ref() const noexcept;

  bool operator==(const string &other) const;
};

template <typename T> struct view {
  T *pointer = nullptr;
  unsigned length = 0;
  [[maybe_unused]] unsigned pad0 = 0;

  constexpr view() noexcept : pointer(nullptr), length(0) {}
  constexpr view(T *ptr, unsigned len) noexcept : pointer(ptr), length(len) {}

  template <typename U>
  constexpr view(const buf<U> &b) noexcept
      : pointer(b.data()), length(b.size()) {}

  const T *data() const noexcept { return pointer; }
  T *data() noexcept { return pointer; }
  unsigned size() const noexcept { return length; }
  bool empty() const noexcept { return length == 0; }

  const T &operator[](unsigned idx) const noexcept { return pointer[idx]; }
  T &operator[](unsigned idx) noexcept { return pointer[idx]; }

  view slice(unsigned from, unsigned to) const noexcept {
    if (from > length)
      from = length;
    if (to > length)
      to = length;
    if (from > to)
      to = from;
    return view(pointer + from, to - from);
  }

  view slice(unsigned from) const noexcept { return slice(from, length); }

  bool operator==(const view<T> &other) const {
    if (size() != other.size())
      return false;
    for (unsigned i = 0; i < size(); i++)
      if (data()[i] != other.data()[i])
        return false;
    return true;
  }
};

template <typename T> struct buf {
  T *pointer = nullptr;
  unsigned length = 0;
  unsigned capacity = 0;

  void destroy() noexcept {
    if (pointer) {
      delete[] pointer;
    }
  }

  constexpr buf() noexcept : pointer(nullptr), length(0), capacity(0) {}

  explicit buf(unsigned cap) : length(0), capacity(cap) {
    if (capacity > 0)
      pointer = new T[capacity];
  }

  buf(const buf &other) : length(other.length), capacity(other.length) {
    if (capacity > 0) {
      pointer = new T[capacity];
      for (unsigned i = 0; i < length; ++i)
        pointer[i] = other.pointer[i];
    }
  }

  buf(buf &&other) noexcept
      : pointer(other.pointer), length(other.length), capacity(other.capacity) {
    other.pointer = nullptr;
    other.length = 0;
    other.capacity = 0;
  }

  buf &operator=(const buf &other) {
    if (this != &other) {
      destroy();
      length = other.length;
      capacity = other.length;
      if (capacity > 0) {
        pointer = new T[capacity];
        for (unsigned i = 0; i < length; ++i)
          pointer[i] = other.pointer[i];
      } else {
        pointer = nullptr;
      }
    }
    return *this;
  }

  buf &operator=(buf &&other) noexcept {
    if (this != &other) {
      destroy();
      pointer = other.pointer;
      length = other.length;
      capacity = other.capacity;
      other.pointer = nullptr;
      other.length = 0;
      other.capacity = 0;
    }
    return *this;
  }

  ~buf() { destroy(); }

  void resize(unsigned ncap) {
    if (ncap < length)
      ncap = length;
    if (ncap == capacity)
      return;

    T *nptr = ncap > 0 ? new T[ncap] : nullptr;
    for (unsigned i = 0; i < length; ++i)
      nptr[i] = move(pointer[i]);
    delete[] pointer;
    pointer = nptr;
    capacity = ncap;
  }

  void push(const T &val) {
    if (length + 1 > capacity)
      resize(capacity == 0 ? 4 : capacity * 2);
    pointer[length++] = val;
  }

  void push(T &&val) {
    if (length + 1 > capacity)
      resize(capacity == 0 ? 4 : capacity * 2);
    pointer[length++] = move(val);
  }

  void push(const T *src_data, unsigned add_len) {
    if (add_len == 0)
      return;
    if (length + add_len > capacity)
      resize(max(capacity == 0 ? 4 : capacity * 2, length + add_len));
    for (unsigned i = 0; i < add_len; ++i)
      pointer[length + i] = src_data[i];
    length += add_len;
  }

  void pop() {
    if (length > 0)
      --length;
  }

  T &operator[](unsigned idx) noexcept { return pointer[idx]; }
  const T &operator[](unsigned idx) const noexcept { return pointer[idx]; }

  view<T> slice(unsigned from, unsigned to) const noexcept {
    if (from > length)
      from = length;
    if (to > length)
      to = length;
    if (from > to)
      to = from;
    return ::moosk::view<T>(pointer + from, to - from);
  }

  view<T> slice(unsigned from) const noexcept { return slice(from, length); }

  T *data() const noexcept { return pointer; }
  T *data() noexcept { return pointer; }
  unsigned size() const noexcept { return length; }
  unsigned cap() const noexcept { return capacity; }
  bool empty() const noexcept { return length == 0; }

  view<T> view() const noexcept { return view(data(), size()); }
};

inline strref string::slice(unsigned from, unsigned to) const noexcept {
  unsigned cur_size = size();
  if (from > cur_size)
    from = cur_size;
  if (to > cur_size)
    to = cur_size;
  if (from > to)
    to = from;
  return strref(data() + from, to - from);
}

inline strref string::slice(unsigned from) const noexcept {
  return slice(from, size());
}

inline strref string::ref() const noexcept { return strref(data(), size()); }

inline bool string::operator==(const string &other) const {
  return ref() == other.ref();
}

struct bitset {
  string s = {};

  void clear() { s.clear(); }

  bool get(unsigned pos) const {
    unsigned byte = pos / 8, bit = pos % 8;
    if (byte >= s.size())
      return false;

    return (s.data()[byte] & (1u << bit)) != 0;
  }

  void set(unsigned pos, bool b = true) {
    unsigned byte = pos / 8, bit = pos % 8;
    for (unsigned i = s.size(); i <= byte; i++)
      s.push(0x0);

    if (b)
      s.data()[byte] |= (1u << bit);
    else
      s.data()[byte] &= ~(1u << bit);
  }
};

using hash_t = uint32_t;

template <typename T> hash_t hash(const T &v) { return hash_t(v * 49157); };

template <typename T> hash_t hash(const view<T> &v) {
  hash_t h = 1572869 * v.size();
  for (unsigned i = 0; i < v.size(); i++) {
    h += hash(v[i]);
    h *= 53;
    h |= (h << 5);
  }
  return h;
}

template <> inline hash_t hash(const string &s) { return hash(s.ref()); }
template <typename T> hash_t hash(const buf<T> &b) { return hash(b.view()); }
template <typename T> hash_t hash(const T *p) { return hash(size_t(p)); }
template <typename T> hash_t hash(const refcnt<T> &rc) {
  return hash(rc.get());
}

template <typename K, typename V> struct hmap {
  struct entry {
    K key = {};
    V value = {};
  };

  bitset occupied = {};
  buf<entry> table;
  unsigned count = 0;
  [[maybe_unused]] unsigned pad0 = 0;

  unsigned dist(unsigned a, unsigned b, unsigned cap) const noexcept {
    return (b >= a) ? (b - a) : (cap - a + b);
  }

  void rehash(unsigned new_cap) {
    if (new_cap < 8)
      new_cap = 8;
    buf<entry> old_table = move(table);
    bitset old_occupied = move(occupied);

    table = buf<entry>(new_cap);
    count = 0;
    if (old_table.size() > 0)
      for (unsigned i = 0; i < old_table.size(); ++i)
        if (old_occupied.get(i))
          emplace(move(old_table[i].key), move(old_table[i].value));
  }

  explicit hmap(size_t cap = 16) { rehash(cap); }

  ~hmap() = default;

  hmap(const hmap &) = delete;
  hmap &operator=(const hmap &) = delete;

  hmap(hmap &&other) noexcept
      : occupied(move(other.occupied)), table(move(other.table)),
        count(other.count) {
    other.count = 0;
  }

  hmap &operator=(hmap &&other) noexcept {
    if (this != &other) {
      occupied = move(other.occupied);
      table = move(other.table);
      count = other.count;
      other.count = 0;
    }
    return *this;
  }

  void clear() {
    size_t cap = table.size();
    occupied.clear();
    table = buf<entry>();
    for (unsigned i = 0; i < cap; ++i)
      table.push(entry{});
    count = 0;
  }

  template <typename... Args> V &emplace(const K &key, Args &&...args) {
    if (table.size() == 0 || count >= table.size() * 0.75)
      rehash(table.size() == 0 ? 16 : table.size() * 2);

    unsigned cap = table.size(), idx = hash(key) % cap;
    while (occupied.get(idx)) {
      if (table[idx].key == key) {
        table[idx].value = V(forward<Args>(args)...);
        return table[idx].value;
      }
      idx = (idx + 1) % cap;
    }

    occupied.set(idx);
    table[idx].key = key;
    table[idx].value = V(forward<Args>(args)...);
    ++count;
    return table[idx].value;
  }

  V &operator[](const K &key) { return emplace(key); }

  V &operator[](K &&key) { return emplace(move(key)); }

  V *find(const K &key) const {
    if (table.size() == 0)
      return nullptr;

    unsigned cap = table.size(), idx = hash(key) % cap;
    while (occupied.get(idx)) {
      if (table[idx].key == key)
        return &table[idx].value;
      idx = (idx + 1) % cap;
    }
    return nullptr;
  }

  bool remove(const K &key) {
    if (table.size() == 0)
      return false;

    unsigned cap = table.size(), idx = hash(key) % cap;
    while (occupied.get(idx)) {
      if (table[idx].key == key)
        break;
      idx = (idx + 1) % cap;
    }

    if (!occupied.get(idx))
      return false;

    // Algorithm R: backward-shift deletion
    unsigned curr = idx, next = (curr + 1) % cap;
    while (occupied.get(next)) {
      size_t home = hash(table[next].key) % cap;
      if (dist(home, curr, cap) < dist(home, next, cap)) {
        table[curr] = move(table[next]);
        curr = next;
      }
      next = (next + 1) % cap;
    }

    occupied.set(curr, false);
    table[curr].key = K{};
    table[curr].value = V{};
    --count;
    return true;
  }

  size_t size() const noexcept { return count; }
  bool empty() const noexcept { return count == 0; }

  template <typename F> bool foreach (F &f) {
    for (unsigned i = 0; i < table.size(); i++)
      if (occupied.get(i) && !f(table[i].key, table[i].value))
        return false;
    return true;
  }
};

} // namespace moosk
