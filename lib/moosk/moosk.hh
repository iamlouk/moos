#pragma once

#include "moosk/attrs.hh"
#include "moosk/string.hh" /* freestanding memcpy & friends (::memcpy) */

/* The kernel and userspace builds are freestanding, so the fixed-width
 * types are spelled out here. A native build (the .cc files under
 * tests/moosk, compiled and run natively by lit with -DMOOSK_NATIVE) must
 * NOT redefine them: the host spells
 * int64_t as `long long`, and a conflicting typedef is a hard error. */
#ifdef MOOSK_NATIVE
#include <cstdint>
#include <sys/types.h> /* ssize_t */
#else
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
#endif

/* Lock-discipline tripwire hooks for moosk::spinlock (global scope like
 * moosk_alloc_may_alloc_check in alloc.hh — context hooks, not API).
 * Weak defaults live in alloc.cc (fixed owner token + trap); the kernel
 * and the host runner override them to panic with a message.
 * moosk_spinlock_owner() identifies the current execution context — the
 * per-cpu pointer in the kernel, a fixed token elsewhere — so a spinlock
 * can tell "held by another hart" (spin) from "held by ME" (recursive,
 * would self-deadlock). */
const void *moosk_spinlock_owner(void);
[[noreturn]] void moosk_lock_violation(const char *what, const void *lock);
/* Out-of-memory hook for the shared containers (moosk::buf::resize): the
 * weak default traps, the kernel overrides it to panic naming the size. A
 * native build of the containers links no lib/moosk object, so it carries
 * the trap itself. */
#ifdef MOOSK_NATIVE
[[noreturn]] inline void moosk_oom_violation(unsigned long) {
  __builtin_trap();
}
#else
[[noreturn]] void moosk_oom_violation(unsigned long bytes);
#endif
/* Irq-masking hooks used by moosk::spinlock so a lock is never HELD across
 * a preemption (the owner token is the per-cpu pointer, only valid while
 * irqs are off). Weak no-op defaults live in alloc.cc (host/userspace,
 * single context); the kernel overrides them with hal_irq_save/restore. */
unsigned long moosk_irq_save(void);
void moosk_irq_restore(unsigned long ie);
/* Spin-loop relax hint (arch pause/yield) for the provably-short irq-off
 * spins (spinlock::lock, the BKL). Weak no-op default in alloc.cc; the
 * kernel overrides it with hal_cpu_relax(). Purely a burn hint — the
 * spin itself is unchanged. */
void moosk_cpu_relax(void);

namespace moosk {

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

template <typename T> struct remove_cv {
  using type = T;
};
template <typename T> struct remove_cv<const T> {
  using type = T;
};
template <typename T> struct remove_cv<volatile T> {
  using type = T;
};
template <typename T> struct remove_cv<const volatile T> {
  using type = T;
};

template <typename T> struct remove_cvref {
  using type = typename remove_cv<typename remove_reference<T>::type>::type;
};

template <typename A, typename B> struct is_same {
  static constexpr bool value = false;
};
template <typename A> struct is_same<A, A> {
  static constexpr bool value = true;
};

template <bool B, typename T = void> struct enable_if {};
template <typename T> struct enable_if<true, T> {
  using type = T;
};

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

template <typename T> struct refcnt;
template <typename T> struct weakref;

/* True when the argument pack is exactly one refcnt<T>, however it is
 * qualified. The forwarding constructor below must not swallow a copy or
 * move argument: for a non-const lvalue `refcnt&` it would otherwise be a
 * better match than the copy constructor and try to build a T out of it. */
template <typename T, typename... Args> struct is_refcnt_of {
  static constexpr bool value = false;
};
template <typename T, typename A> struct is_refcnt_of<T, A> {
  static constexpr bool value =
      is_same<typename remove_cvref<A>::type, refcnt<T>>::value;
};

/* Shared ownership. The counters are ATOMIC: a reference may be taken on
 * one hart (e.g. under a lock) and dropped on another (e.g. in task
 * context), which is the whole point of using this in an SMP kernel.
 * The last release destroys the object and frees the allocation, so a
 * caller must not drop the last reference while holding a lock that
 * excludes the allocator (in moos: never under sched_lock, because free()
 * takes the buddy lock). */
template <typename T> struct refcnt {
  struct allocation {
    unsigned strong = 0;
    /* Weak handles PLUS one implicit count held by the strong references.
     * The implicit count is what makes exactly one party free the
     * allocation: without it, a strong release and a weak release racing
     * on different harts can each observe the other's counter at zero and
     * both delete. */
    unsigned weak = 0;
    union {
      T object;
      char bytes[sizeof(T)];
    };

    template <typename... Args>
    allocation(Args &&...args)
        : strong(1), weak(1), object(forward<Args>(args)...) {}

    /* The union member is destroyed explicitly by release(), so the
     * implicit destructor (deleted, because T is not trivially
     * destructible) must be replaced by an empty one. */
    ~allocation() {}
  };

  allocation *a = nullptr;

  /* Drop one weak count; whoever brings it to zero frees the allocation.
   * Exactly one caller can, because the decrement is atomic. */
  static void release_weak(allocation *a) noexcept {
    if (__atomic_sub_fetch(&a->weak, 1, __ATOMIC_ACQ_REL) == 0)
      delete a;
  }

  void release() noexcept {
    if (!a)
      return;
    if (__atomic_sub_fetch(&a->strong, 1, __ATOMIC_ACQ_REL) != 0)
      return;
    a->object.~T();
    release_weak(a); /* the implicit weak count the strong refs held */
    a = nullptr;
  }

  constexpr refcnt() noexcept : a(nullptr) {}

  template <typename... Args, typename = typename enable_if<
                                  !is_refcnt_of<T, Args...>::value>::type>
  explicit refcnt(Args &&...args) : a(new allocation(forward<Args>(args)...)) {}

  refcnt(const refcnt &other) noexcept : a(other.a) {
    if (a)
      __atomic_add_fetch(&a->strong, 1, __ATOMIC_RELAXED);
  }

  refcnt(refcnt &&other) noexcept : a(other.a) { other.a = nullptr; }

  refcnt &operator=(const refcnt &other) noexcept {
    if (this != &other) {
      release();
      a = other.a;
      if (a)
        __atomic_add_fetch(&a->strong, 1, __ATOMIC_RELAXED);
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
  unsigned use_count() const noexcept {
    return a ? __atomic_load_n(&a->strong, __ATOMIC_RELAXED) : 0;
  }
  explicit operator bool() const noexcept { return a != nullptr; }
};

/* Non-owning observer of a refcnt allocation. It keeps the ALLOCATION (not
 * the object) alive, so the object can be observed after the last strong
 * reference is gone. Copy is deleted — one handle per allocation slot, use
 * move to transfer it — because a copy would have to bump the weak count
 * and the point of this type is to be a single cheap observer.
 *
 * get() is a check-then-use: it returns non-null only while a strong
 * reference exists, but another hart can drop the last one immediately
 * afterwards. A caller that needs the object to stay alive must hold a
 * refcnt, not a weakref. */
template <typename T> struct weakref {
  typename refcnt<T>::allocation *a = nullptr;

  void release() noexcept {
    if (!a)
      return;
    refcnt<T>::release_weak(a);
    a = nullptr;
  }

  constexpr weakref() noexcept : a(nullptr) {}

  weakref(const refcnt<T> &rc) : a(rc.a) {
    if (a)
      __atomic_add_fetch(&a->weak, 1, __ATOMIC_RELAXED);
  }

  ~weakref() { release(); }

  weakref(const weakref &other) = delete;
  weakref &operator=(const weakref &other) = delete;

  weakref(weakref &&other) noexcept : a(other.a) { other.a = nullptr; }

  weakref &operator=(weakref &&other) noexcept {
    if (this != &other) {
      release();
      a = other.a;
      other.a = nullptr;
    }
    return *this;
  }

  bool valid() const noexcept {
    return a && __atomic_load_n(&a->strong, __ATOMIC_ACQUIRE) > 0;
  }
  T *get() const noexcept { return valid() ? &a->object : nullptr; }
  unsigned use_count() const noexcept {
    return a ? __atomic_load_n(&a->strong, __ATOMIC_RELAXED) : 0;
  }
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

/* Test-and-set spinlock. lock() masks irqs (moosk_irq_save) and unlock()
 * restores them, so a spinlock is NEVER held across a preemption — the
 * holder cannot be preempted and migrated to another hart while holding
 * (which made the per-cpu owner token mismatch on unlock: a false-looking
 * "unlock by non-owner", and worse, the next task could wedge on the
 * migrated lock). MOOSK_LOCKABLE + the empty MOOSK_ACQUIRE()/MOOSK_RELEASE()
 * (= "this") on lock/unlock let clang -Wthread-safety track it. try_lock is
 * deliberately unannotated: try_capability cannot take `this`.
 *
 * Permanent tripwires (owner recorded on acquire, like sleep_lock): a
 * recursive acquire by the holder and an unlock by a non-holder are loud
 * failures, not a silent self-deadlock or a flag cleared under the
 * holder's feet. Sound because the lock is held with irqs off, so the
 * holder is always on the current cpu. */
struct MOOSK_LOCKABLE spinlock {
  volatile unsigned char held = 0;
  const void *owner = nullptr; /* holder token, valid while held */
  unsigned long ie = 0; /* irq state saved by lock(), restored by unlock */

  void lock() noexcept MOOSK_ACQUIRE() {
    /* Keep the saved state in a local and publish it only once the lock is
     * OURS: a waiter that wrote `ie` while still spinning would hand its own
     * irq state to the holder, whose unlock() would then restore the wrong
     * mask (irqs enabled inside a critical section). */
    const unsigned long saved = moosk_irq_save();
    const void *me = moosk_spinlock_owner();
    if (__atomic_load_n(&held, __ATOMIC_ACQUIRE) && owner == me)
      moosk_lock_violation("recursive lock", this);
    /* provably-short irq-off spin (irqs masked above): real waits use
     * waitqs, this is only the uncontended-mostly fast path + contention */
    while (__atomic_test_and_set(&held, __ATOMIC_ACQUIRE))
      moosk_cpu_relax();
    __atomic_store_n(&owner, me, __ATOMIC_RELEASE);
    ie = saved;
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
  }
  void unlock() noexcept MOOSK_RELEASE() {
    const void *me = moosk_spinlock_owner();
    if (!__atomic_load_n(&held, __ATOMIC_ACQUIRE) || owner != me)
      moosk_lock_violation("unlock by non-owner", this);
    __atomic_store_n(&owner, nullptr, __ATOMIC_RELEASE);
    __atomic_thread_fence(__ATOMIC_RELEASE);
    __atomic_clear(&held, __ATOMIC_RELEASE);
    moosk_irq_restore(ie);
  }
  bool try_lock() noexcept {
    const unsigned long saved = moosk_irq_save();
    bool succ = !__atomic_test_and_set(&held, __ATOMIC_ACQUIRE);
    if (succ) {
      __atomic_store_n(&owner, moosk_spinlock_owner(), __ATOMIC_RELEASE);
      ie = saved;
    } else {
      moosk_irq_restore(saved);
    }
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

/// (ptr, len) pair for the %v printf conversion. A plain aggregate on
/// purpose: varargs requires a POD type, which strref is not (it has a
/// user-provided default ctor), and a length-prefixed conversion means no
/// caller ever needs a NUL-terminated copy of a moosk::string.
struct strarg {
  const char *ptr;
  unsigned len;
};

template <typename T> struct view {
  T *pointer = nullptr;
  unsigned length = 0;
  [[maybe_unused]] unsigned pad0 = 0;

  constexpr view() noexcept : pointer(nullptr), length(0) {}
  constexpr view(T *ptr, unsigned len) noexcept : pointer(ptr), length(len) {}

  /// from a string literal: the length is the array bound, so this is the
  /// one place a NUL is not needed (and never scanned for)
  template <size_t N>
  constexpr view(const char (&arr)[N]) noexcept : pointer(arr), length(N - 1) {}

  template <typename U>
  constexpr view(const buf<U> &b) noexcept
      : pointer(b.data()), length(b.size()) {}

  const T *data() const noexcept { return pointer; }
  T *data() noexcept { return pointer; }
  unsigned size() const noexcept { return length; }
  bool empty() const noexcept { return length == 0; }

  strarg arg() const noexcept { return {pointer, length}; }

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

  /// index of the first c, or size() if absent
  unsigned find(char c) const noexcept {
    for (unsigned i = 0; i < length; i++)
      if (pointer[i] == c)
        return i;
    return length;
  }

  bool starts_with(view<T> prefix) const noexcept {
    if (prefix.size() > size())
      return false;
    for (unsigned i = 0; i < prefix.size(); i++)
      if (pointer[i] != prefix[i])
        return false;
    return true;
  }

  bool operator==(const view<T> &other) const {
    if (size() != other.size())
      return false;
    for (unsigned i = 0; i < size(); i++)
      if (data()[i] != other.data()[i])
        return false;
    return true;
  }

  bool operator!=(const view<T> &other) const { return !(*this == other); }
};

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

  void init(const char *data, unsigned len) {
    if (len <= SSO_CAP) {
      sso.len = uint8_t(len);
      if (len > 0 && data)
        memcpy(sso.buf, data, len);
    } else {
      heap.size = len | ON_HEAP_MARKER;
      heap.capacity = len;
      heap.ptr = new char[len];
      if (!heap.ptr)
        moosk_oom_violation(len); /* noreturn: never memcpy through NULL */
      if (len > 0 && data)
        memcpy(heap.ptr, data, len);
    }
  }

  constexpr string() noexcept {
    sso.len = 0;
    for (unsigned i = 0; i < SSO_CAP; ++i)
      sso.buf[i] = 0;
  }

  template <size_t N> string(const char (&arr)[N]) {
    static_assert(N > 0, "Array cannot be empty");
    /* a literal is NUL-terminated, but a plain char[N] need not be: only
     * drop the last byte when it actually is a NUL */
    init(arr, (arr[N - 1] == '\0') ? N - 1 : N);
  }

  string(const char *data, unsigned len) { init(data, len); }

  string(strref s) { init(s.data(), s.size()); }

  string &operator=(strref s) {
    destroy();
    init(s.data(), s.size());
    return *this;
  }

  /* exact match for a literal, otherwise `s = "x"` is ambiguous between
   * operator=(strref) and operator=(const string &) */
  template <size_t N> string &operator=(const char (&arr)[N]) {
    destroy();
    init(arr, (arr[N - 1] == '\0') ? N - 1 : N);
    return *this;
  }

  strarg arg() const noexcept { return {data(), size()}; }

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

    if (ncap <= SSO_CAP) {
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
      char *newptr = new char[ncap];
      if (!newptr)
        moosk_oom_violation(ncap); /* noreturn: never memcpy through NULL */
      memcpy(newptr, data(), csize);
      if (!is_sso())
        delete[] heap.ptr;
      heap.ptr = newptr;
      heap.size = csize | ON_HEAP_MARKER;
      heap.capacity = ncap;
    }
  }

  ~string() { destroy(); }

  void clear() {
    destroy();
    sso.len = 0;
  }

  /// drop everything past n bytes (no-op when n >= size())
  void truncate(unsigned n) noexcept {
    if (n >= size())
      return;
    if (is_sso())
      sso.len = (uint8_t)n;
    else
      heap.size = n | ON_HEAP_MARKER;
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
    if (unsigned ccap = cap(); nsize > ccap)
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
  void push(strref s) { push(s.data(), s.size()); }

  template <size_t N> void push(const char (&arr)[N]) noexcept {
    static_assert(N > 0, "Array cannot be empty");
    push(arr, (arr[N - 1] == '\0') ? N - 1 : N);
  }

  strref slice(unsigned from, unsigned to) const noexcept;
  strref slice(unsigned from) const noexcept;
  strref ref() const noexcept;

  bool operator==(const string &other) const;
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

  /* a failed allocation leaves the buffer EMPTY (data() == nullptr), which
   * is this type's OOM channel: callers of the size-taking ctor check it */
  explicit buf(unsigned cap) : length(0), capacity(cap) {
    if (capacity > 0 && !(pointer = new T[capacity]))
      capacity = 0;
  }

  buf(const buf &other) : length(other.length), capacity(other.length) {
    if (capacity > 0 && !(pointer = new T[capacity])) {
      length = 0;
      capacity = 0;
      return;
    }
    for (unsigned i = 0; i < length; ++i)
      pointer[i] = other.pointer[i];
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
      pointer = nullptr;
      length = other.length;
      capacity = other.length;
      if (capacity > 0 && !(pointer = new T[capacity]))
        length = 0, capacity = 0; /* OOM: empty, see the size-taking ctor */
      for (unsigned i = 0; i < length; ++i)
        pointer[i] = other.pointer[i];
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

  /// grow the allocation to ncap elements; false = out of memory, buffer
  /// unchanged. Callers that must report OOM use this, not resize().
  bool try_resize(unsigned ncap) {
    if (ncap < length)
      ncap = length;
    if (ncap == capacity)
      return true;

    T *nptr = ncap > 0 ? new T[ncap] : nullptr;
    if (ncap > 0 && !nptr)
      return false;
    for (unsigned i = 0; i < length; ++i)
      nptr[i] = move(pointer[i]);
    delete[] pointer;
    pointer = nptr;
    capacity = ncap;
    return true;
  }

  /// grow or die: the push()/bitset() primitives have no way to report OOM,
  /// so a caller holding a size it got from elsewhere must check first
  void resize(unsigned ncap) {
    if (!try_resize(ncap))
      moosk_oom_violation(sizeof(T) * (unsigned long)ncap);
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

/* Bit vector over a byte buffer. hmap uses it as its occupancy map: one
 * bit per slot, so a slot is either occupied or empty and no sentinel key
 * values are needed — any K works, including one with no spare bit
 * pattern. */
struct bitset {
  string s = {};

  /* how many bits this set can hold without growing */
  unsigned size() const noexcept { return s.size() * 8; }

  void resize(unsigned nbits) {
    unsigned nbytes = (nbits + 7) / 8;
    while (s.size() < nbytes)
      s.push(0x0);
  }

  void clear() { s.clear(); }

  /* zero every bit but keep the allocation */
  void reset() {
    for (unsigned i = 0; i < s.size(); i++)
      s.data()[i] = 0;
  }

  bool get(unsigned pos) const {
    unsigned byte = pos / 8, bit = pos % 8;
    if (byte >= s.size())
      return false;

    return (s.data()[byte] & (1u << bit)) != 0;
  }

  void set(unsigned pos, bool b = true) {
    unsigned byte = pos / 8, bit = pos % 8;
    resize(pos + 1);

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

/* Open-addressing hash map, LLVM-DenseMap-shaped: closed addressing with
 * linear probing, occupancy in a bitset (one bit per slot, so no sentinel
 * key values are needed and any K works), power-of-two capacity indexed
 * with a mask instead of a modulo, and Algorithm R (backward-shift)
 * deletion.
 *
 * Linear probing is a hard requirement for Algorithm R: the shift only
 * keeps lookups correct while every key's probe sequence is the contiguous
 * run starting at its home slot. Do not switch to quadratic probing
 * without also switching to tombstones.
 *
 * K needs operator== and a hash() overload; V must be default
 * constructible, because every slot is default constructed up front.
 */
template <typename K, typename V> struct hmap {
  struct entry {
    K key = {};
    V value = {};
  };

  static constexpr unsigned MIN_CAP = 8;
  static constexpr unsigned NOT_FOUND = ~0u;

  buf<entry> table;
  bitset occupied;
  unsigned count = 0;

  unsigned capacity() const noexcept { return table.size(); }
  size_t size() const noexcept { return count; }
  bool empty() const noexcept { return count == 0; }

  /* Grow at 3/4 load. Linear probing degrades sharply past that, and
   * Algorithm R's shift walks the whole probe run, so the runs have to
   * stay short. */
  bool needs_grow() const noexcept {
    return capacity() == 0 || count * 4 >= capacity() * 3;
  }

  static unsigned round_up_pow2(unsigned n) noexcept {
    unsigned cap = MIN_CAP;
    while (cap < n)
      cap <<= 1;
    return cap;
  }

  /* forward distance from a to b around a ring of cap slots */
  static unsigned dist(unsigned a, unsigned b, unsigned cap) noexcept {
    return (b >= a) ? (b - a) : (cap - a + b);
  }

  /* Slot holding key, or NOT_FOUND. Stops at the first empty slot: with
   * linear probing and backward-shift deletion every key is reachable
   * before the first hole in its probe run. */
  unsigned slot_of(const K &key) const noexcept {
    unsigned cap = capacity();
    if (cap == 0)
      return NOT_FOUND;
    unsigned idx = hash(key) & (cap - 1);
    while (occupied.get(idx)) {
      if (table[idx].key == key)
        return idx;
      idx = (idx + 1) & (cap - 1);
    }
    return NOT_FOUND;
  }

  /* first empty slot in key's probe run; the caller guarantees room */
  unsigned free_slot(const K &key) const noexcept {
    unsigned cap = capacity();
    unsigned idx = hash(key) & (cap - 1);
    while (occupied.get(idx))
      idx = (idx + 1) & (cap - 1);
    return idx;
  }

  explicit hmap(unsigned cap = MIN_CAP) { rehash(cap); }

  hmap(const hmap &) = delete;
  hmap &operator=(const hmap &) = delete;

  hmap(hmap &&other) noexcept
      : table(move(other.table)), occupied(move(other.occupied)),
        count(other.count) {
    other.count = 0;
  }

  hmap &operator=(hmap &&other) noexcept {
    if (this != &other) {
      table = move(other.table);
      occupied = move(other.occupied);
      count = other.count;
      other.count = 0;
    }
    return *this;
  }

  void rehash(unsigned new_cap) {
    unsigned cap = round_up_pow2(new_cap);

    buf<entry> old_table = move(table);
    bitset old_occupied = move(occupied);
    unsigned old_cap = old_table.size();

    table = buf<entry>(cap);
    for (unsigned i = 0; i < cap; i++)
      table.push(entry{});
    occupied = bitset{};
    occupied.resize(cap);
    count = 0;

    /* insert_raw, not insert: the table is already sized, and the public
     * path would re-check the load factor in the middle of a rehash */
    for (unsigned i = 0; i < old_cap; i++)
      if (old_occupied.get(i))
        insert_raw(move(old_table[i].key), move(old_table[i].value));
  }

  /* make room for at least n entries without rehashing again */
  void reserve(unsigned n) {
    if (n * 4 >= capacity() * 3)
      rehash(n * 2);
  }

  /* place key/value in a slot known to be free: no lookup, no growth */
  V &insert_raw(K &&key, V &&value) {
    unsigned idx = free_slot(key);
    occupied.set(idx);
    table[idx].key = move(key);
    table[idx].value = move(value);
    ++count;
    return table[idx].value;
  }

  /* Insert only if absent, and return the value now in the map — the
   * existing one when the key was already there, so this never
   * overwrites. */
  V &insert(const K &key, const V &value) {
    unsigned idx = slot_of(key);
    if (idx != NOT_FOUND)
      return table[idx].value;
    if (needs_grow())
      rehash(capacity() * 2);
    return insert_raw(K(key), V(value));
  }

  /* insert or overwrite */
  template <typename... Args> V &emplace(const K &key, Args &&...args) {
    unsigned idx = slot_of(key);
    if (idx != NOT_FOUND) {
      table[idx].value = V(forward<Args>(args)...);
      return table[idx].value;
    }
    if (needs_grow())
      rehash(capacity() * 2);
    return insert_raw(K(key), V(forward<Args>(args)...));
  }

  V &operator[](const K &key) { return emplace(key); }

  V *find(const K &key) noexcept {
    unsigned idx = slot_of(key);
    return idx == NOT_FOUND ? nullptr : &table[idx].value;
  }

  const V *find(const K &key) const noexcept {
    unsigned idx = slot_of(key);
    return idx == NOT_FOUND ? nullptr : &table[idx].value;
  }

  bool contains(const K &key) const noexcept {
    return slot_of(key) != NOT_FOUND;
  }

  /* Algorithm R (Knuth): after removing the entry at idx, walk the rest of
   * the probe run and shift each entry back into the hole whenever its
   * home slot is not inside the gap. Every probe sequence stays
   * contiguous, so no tombstones accumulate and lookups never degrade. */
  bool erase(const K &key) {
    unsigned idx = slot_of(key);
    if (idx == NOT_FOUND)
      return false;

    unsigned cap = capacity();
    unsigned hole = idx, next = (hole + 1) & (cap - 1);
    while (occupied.get(next)) {
      unsigned home = hash(table[next].key) & (cap - 1);
      /* home outside the arc (hole, next] means next can move back */
      if (dist(home, hole, cap) < dist(home, next, cap)) {
        table[hole] = move(table[next]);
        hole = next;
      }
      next = (next + 1) & (cap - 1);
    }

    occupied.set(hole, false);
    table[hole].key = K{};
    table[hole].value = V{};
    --count;
    return true;
  }

  /* f(key, value) for every entry; return false from f to stop early */
  template <typename F> bool foreach (F f) {
    for (unsigned i = 0; i < capacity(); i++)
      if (occupied.get(i) && !f(table[i].key, table[i].value))
        return false;
    return true;
  }

  template <typename F> bool foreach (F f) const {
    for (unsigned i = 0; i < capacity(); i++)
      if (occupied.get(i) && !f(table[i].key, table[i].value))
        return false;
    return true;
  }

  /* drop every entry but keep the capacity */
  void clear() {
    for (unsigned i = 0; i < capacity(); i++)
      if (occupied.get(i)) {
        table[i].key = K{};
        table[i].value = V{};
      }
    occupied.reset();
    count = 0;
  }
};

} // namespace moosk
