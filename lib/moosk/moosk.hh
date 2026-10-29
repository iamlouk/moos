#pragma once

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

template <typename T>
struct is_trivially_copyable {
  static constexpr bool value = __is_trivially_copyable(T);
};

template <typename T>
struct is_trivially_destructible {
  static constexpr bool value = __is_trivially_destructible(T);
};

template <typename T> constexpr const T &min(const T &a, const T &b) {
  return (b < a) ? b : a;
}

template <typename T> constexpr const T &max(const T &a, const T &b) {
  return (a < b) ? b : a;
}

template <typename T> struct refcnt {
private:
  struct cntrl_block {
    size_t ref_count = 0;
    T object = {};

    template <typename... Args>
    cntrl_block(Args &&...args)
        : ref_count(1), object(forward<Args>(args)...) {}
  };

  cntrl_block *cb = nullptr;

  void release() noexcept {
    if (cb)
      if (--cb->ref_count == 0)
        delete cb;
  }

public:
  constexpr refcnt() noexcept : cb(nullptr) {}

  template <typename... Args>
  explicit refcnt(Args &&...args)
      : cb(new cntrl_block(forward<Args>(args)...)) {}

  refcnt(const refcnt &other) noexcept : cb(other.cb) {
    if (cb)
      ++cb->ref_count;
  }

  refcnt(refcnt &&other) noexcept : cb(other.cb) { other.cb = nullptr; }

  refcnt &operator=(const refcnt &other) noexcept {
    if (this != &other) {
      release();
      cb = other.cb;
      if (cb)
        ++cb->ref_count;
    }
    return *this;
  }

  refcnt &operator=(refcnt &&other) noexcept {
    if (this != &other) {
      release();
      cb = other.cb;
      other.cb = nullptr;
    }
    return *this;
  }

  ~refcnt() { release(); }

  T &operator*() const noexcept { return cb->object; }
  T *operator->() const noexcept { return &cb->object; }
  T *get() const noexcept { return cb ? &cb->object : nullptr; }

  size_t use_count() const noexcept { return cb ? cb->ref_count : 0; }

  explicit operator bool() const noexcept { return cb != nullptr; }
};

static inline void *memcpy(void *dest, const void *src, size_t n) {
  auto *d = (unsigned char *)(dest);
  const auto *s = (const unsigned char *)(src);
  for (size_t i = 0; i < n; ++i)
    d[i] = s[i];
  return dest;
}

/* Fixed-storage function object: type-erased callable with inline capture
 * storage (CAP bytes, no heap). Captures beyond CAP fail at compile time;
 * captures must be trivially copyable/destructible (the bytes are memcpy'd
 * around, never constructed/destroyed in place). For anything bigger use
 * an ops table + void *arg. */
template <typename Sig> struct fn;

template <typename R, typename... Args> struct fn<R(Args...)> {
  static constexpr size_t CAP = 3 * sizeof(void *);

  R (*invoke)(void *cap, Args...) = nullptr;
  unsigned char cap[CAP] = {};

  fn() = default;

  template <typename F>
  fn(F f) { /* by value: function names decay to pointers */
    static_assert(sizeof(F) <= CAP,
                  "moosk::fn capture too large (max 3 pointers); use an ops "
                  "table + void *arg instead");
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

template <typename T> struct view;
template <typename T> struct buf;

using strref = view<const char>;

class string {
private:
  static constexpr size_t SSO_CAP = 23;

  // Bit 7 of the final byte (len) or Bit 63 of size distinguishes SSO vs Heap.
  union {
    struct {
      char buf[23];
      uint8_t len;
    } sso = {};
    struct {
      char *ptr;
      size_t capacity;
      size_t size;
    } heap;
  };

  static_assert(sizeof(sso) == sizeof(heap));

  bool is_sso() const noexcept {
    const unsigned char *bytes = (const unsigned char *)(this);
    return (bytes[23] & 0x80) == 0;
  }

  void destroy() noexcept {
    if (!is_sso() && heap.ptr)
      delete[] heap.ptr;
  }

  void init(const char *data, size_t len) {
    if (len <= SSO_CAP) {
      sso.len = uint8_t(len);
      if (len > 0 && data)
        memcpy(sso.buf, data, len);
    } else {
      heap.size = len | (1ULL << 63);
      heap.capacity = len;
      heap.ptr = new char[len];
      if (len > 0 && data)
        memcpy(heap.ptr, data, len);
    }
  }

public:
  constexpr string() noexcept {
    sso.len = 0;
    for (size_t i = 0; i < 23; ++i)
      sso.buf[i] = 0;
  }

  template <size_t N> string(const char (&arr)[N]) {
    static_assert(N > 0, "Array cannot be empty");
    constexpr size_t len = (arr[N - 1] == '\0') ? N - 1 : N;
    init(arr, len);
  }

  string(const char *data, size_t len) { init(data, len); }

  string(const string &other) { init(other.data(), other.size()); }

  string(string &&other) noexcept {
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

  void resize(size_t ncap) {
    size_t csize = size();
    if (ncap < csize)
      ncap = csize;

    if (ncap <= SSO_CAP) {
      if (!is_sso()) {
        char tmp[SSO_CAP];
        const char *old = heap.ptr;
        memcpy(tmp, old, csize);
        delete[] old;
        for (size_t i = 0; i < csize; ++i)
          sso.buf[i] = tmp[i];
        sso.len = (unsigned char)(csize);
      }
    } else {
      char *newptr = new char[ncap];
      memcpy(newptr, data(), csize);
      if (!is_sso())
        delete[] heap.ptr;
      heap.ptr = newptr;
      heap.size = csize | (1ULL << 63);
      heap.capacity = ncap;
    }
  }

  ~string() { destroy(); }

  const char *data() const noexcept { return is_sso() ? sso.buf : heap.ptr; }
  size_t size() const noexcept {
    return is_sso() ? (sso.len & 0x7F) : (heap.size & ~(1ULL << 63));
  }
  size_t cap() const noexcept { return is_sso() ? SSO_CAP : heap.capacity; }
  bool empty() const noexcept { return size() == 0; }

  void push(const char *src, size_t len) {
    if (len == 0)
      return;

    size_t csize = size(), nsize = csize + len;
    if (size_t ccap = cap(); nsize > ccap)
      resize(max(ccap * 2, nsize));

    char *dest = is_sso() ? sso.buf : heap.ptr;
    for (size_t i = 0; i < len; ++i)
      dest[csize + i] = src[i];

    if (is_sso())
      sso.len = (unsigned char)(nsize);
    else
      heap.size = nsize | (1ULL << 63);
  }

  void push(char c) { push(&c, 1); }

  void push(const string &other) { push(other.data(), other.size()); }

  template <size_t N> void push(const char (&arr)[N]) noexcept {
    static_assert(N > 0, "Array cannot be empty");
    constexpr size_t len = (arr[N - 1] == '\0') ? N - 1 : N;
    push(arr, len);
  }

  strref slice(size_t from, size_t to) const noexcept;
  strref slice(size_t from) const noexcept;
};

template <typename T> struct view {
private:
  T *pointer = nullptr;
  size_t length = 0;

public:
  constexpr view() noexcept : pointer(nullptr), length(0) {}
  constexpr view(T *ptr, size_t len) noexcept : pointer(ptr), length(len) {}

  template <typename U>
  constexpr view(const buf<U> &b) noexcept
      : pointer(b.data()), length(b.size()) {}

  const T *data() const noexcept { return pointer; }
  T *data() noexcept { return pointer; }
  size_t size() const noexcept { return length; }
  bool empty() const noexcept { return length == 0; }

  const T &operator[](size_t idx) const noexcept { return pointer[idx]; }
  T &operator[](size_t idx) noexcept { return pointer[idx]; }

  view slice(size_t from, size_t to) const noexcept {
    if (from > length)
      from = length;
    if (to > length)
      to = length;
    if (from > to)
      to = from;
    return view(pointer + from, to - from);
  }

  view slice(size_t from) const noexcept { return slice(from, length); }
};

template <typename T> struct buf {
private:
  T *pointer = nullptr;
  size_t length = 0;
  size_t capacity = 0;

  void destroy() noexcept {
    if (pointer) {
      delete[] pointer;
    }
  }

public:
  constexpr buf() noexcept : pointer(nullptr), length(0), capacity(0) {}

  explicit buf(size_t cap) : length(0), capacity(cap) {
    if (capacity > 0)
      pointer = new T[capacity];
  }

  buf(const buf &other) : length(other.length), capacity(other.length) {
    if (capacity > 0) {
      pointer = new T[capacity];
      for (size_t i = 0; i < length; ++i)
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
        for (size_t i = 0; i < length; ++i)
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

  void resize(size_t ncap) {
    if (ncap < length)
      ncap = length;
    if (ncap == capacity)
      return;

    T *nptr = ncap > 0 ? new T[ncap] : nullptr;
    for (size_t i = 0; i < length; ++i)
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

  void push(const T *src_data, size_t add_len) {
    if (add_len == 0)
      return;
    if (length + add_len > capacity)
      resize(max(capacity == 0 ? 4 : capacity * 2, length + add_len));
    for (size_t i = 0; i < add_len; ++i) {
      pointer[length + i] = src_data[i];
    }
    length += add_len;
  }

  void pop() {
    if (length > 0)
      --length;
  }

  T &operator[](size_t idx) noexcept { return pointer[idx]; }
  const T &operator[](size_t idx) const noexcept { return pointer[idx]; }

  view<T> slice(size_t from, size_t to) const noexcept {
    if (from > length)
      from = length;
    if (to > length)
      to = length;
    if (from > to)
      to = from;
    return view<T>(pointer + from, to - from);
  }

  view<T> slice(size_t from) const noexcept { return slice(from, length); }

  T *data() const noexcept { return pointer; }
  T *data() noexcept { return pointer; }
  size_t size() const noexcept { return length; }
  size_t cap() const noexcept { return capacity; }
  bool empty() const noexcept { return length == 0; }
};

inline strref string::slice(size_t from, size_t to) const noexcept {
  size_t cur_size = size();
  if (from > cur_size)
    from = cur_size;
  if (to > cur_size)
    to = cur_size;
  if (from > to)
    to = from;
  return strref(data() + from, to - from);
}

inline strref string::slice(size_t from) const noexcept { return slice(from, size()); }

} // namespace moosk
