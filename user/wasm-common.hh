/* Shared boilerplate for the freestanding wasm32 apps (snake-wasm, gol-wasm):
 * typedefs, the "moos" fb and WASI imports, wasi:io/poll pacing, argv access,
 * stdout helpers, framebuffer cell drawing, and the mem functions plus strlen
 * that clang may emit calls to even with -nostdlib. Include as
 * "../wasm-common.hh". */
#ifndef MOOS_USER_WASM_COMMON_HH
#define MOOS_USER_WASM_COMMON_HH

typedef int i32;
typedef long long i64;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef unsigned short u16;
typedef unsigned char u8;

__attribute__((import_module("moos"), import_name("fb_map"))) extern i32
moos_fb_map(void);
__attribute__((import_module("moos"), import_name("fb_dims"))) extern i64
moos_fb_dims(void);
__attribute__((import_module("moos"), import_name("fb_flush"))) extern i32
moos_fb_flush(void);

__attribute__((import_module("wasi_snapshot_preview1"),
               import_name("fd_write"))) extern i32
wasi_fd_write(i32 fd, i32 iovs, i32 iovs_len, i32 nwritten);
__attribute__((import_module("wasi_snapshot_preview1"),
               import_name("fd_read"))) extern i32
wasi_fd_read(i32 fd, i32 iovs, i32 iovs_len, i32 nread);
__attribute__((import_module("wasi_snapshot_preview1"),
               import_name("clock_time_get"))) extern i32
wasi_clock_time_get(i32 clock_id, i64 precision, i32 time_ptr);
__attribute__((import_module("wasi_snapshot_preview1"),
               import_name("args_sizes_get"))) extern i32
wasi_args_sizes_get(i32 argc_ptr, i32 buf_size_ptr);
__attribute__((import_module("wasi_snapshot_preview1"),
               import_name("args_get"))) extern i32
wasi_args_get(i32 argv_ptr, i32 argv_buf);
__attribute__((import_module("wasi_snapshot_preview1"),
               import_name("proc_exit"))) extern void
wasi_proc_exit(i32 code) __attribute__((noreturn));
__attribute__((import_module("wasi:io/poll@0.2.0"),
               import_name("poll-oneoff"))) extern i32
wasi2_poll_oneoff(i32 in, i32 out, i32 nsubs, i32 nevents);

/* wasip2 poll subscription/event wire layout (48/32 bytes, little-endian) */
struct poll_sub {
  u64 userdata;
  u8 kind; /* 0 = clock, 1 = fd_read, 2 = fd_write */
  u8 pad0[7];
  union {
    u32 clock_id;
    u32 fd;
  } u;
  u64 timeout; /* clock, ns */
  u64 precision;
  u16 flags; /* clock: bit0 = abstime */
  u8 pad1[6];
};
struct poll_event {
  u64 userdata;
  u16 error;
  u8 kind;
  u8 pad0[5];
  u64 nbytes;
  u16 flags; /* fd event: bit0 = hangup */
  u8 pad1[6];
};
static_assert(sizeof(struct poll_sub) == 48, "wasip2 subscription size");
static_assert(sizeof(struct poll_event) == 32, "wasip2 event size");
#define POLL_KIND_CLOCK 0
#define POLL_KIND_FD_READ 1
#define POLL_CLOCK_MONOTONIC 1
#define WASI_CLOCK_REALTIME 0
#define WASI_CLOCK_MONOTONIC 1
#define POLL_SUB_FD 1    /* userdata tag of the stdin subscription */
#define POLL_SUB_CLOCK 2 /* userdata tag of the clock subscription */

static struct poll_sub g_poll_subs[2];
static struct poll_event g_poll_events[2];

/* block in wasi:io/poll poll-oneoff until stdin is readable or timeout_ms
 * elapses; returns the event count (>= 1) with g_poll_events[] filled, or -1
 * on a host-call error */
static i32 poll_wait(i64 timeout_ms) {
  g_poll_subs[0].userdata = POLL_SUB_FD;
  g_poll_subs[0].kind = POLL_KIND_FD_READ;
  g_poll_subs[0].u.fd = 0;
  g_poll_subs[1].userdata = POLL_SUB_CLOCK;
  g_poll_subs[1].kind = POLL_KIND_CLOCK;
  g_poll_subs[1].u.clock_id = POLL_CLOCK_MONOTONIC;
  g_poll_subs[1].timeout = (u64)timeout_ms * 1000000ull;
  i32 nev = 0;
  if (wasi2_poll_oneoff((i32)(unsigned long)&g_poll_subs,
                        (i32)(unsigned long)&g_poll_events, 2,
                        (i32)(unsigned long)&nev) != 0)
    return -1;
  return nev;
}

extern "C" unsigned long strlen(const char *s) {
  unsigned long n = 0;
  while (s[n])
    n++;
  return n;
}

#define MAX_ARGS 8
#define ARG_BUF_CAP 256

static i32 g_arg_ptrs[MAX_ARGS];
static char g_arg_buf[ARG_BUF_CAP];

/* fetch argv from WASI into g_arg_ptrs/g_arg_buf; returns the clamped argc */
static i32 args_init(void) {
  i32 argc = 0, buf_size = 0;
  wasi_args_sizes_get((i32)(unsigned long)&argc, (i32)(unsigned long)&buf_size);
  if (argc > MAX_ARGS)
    argc = MAX_ARGS;
  if (buf_size > ARG_BUF_CAP)
    return -1; /* argv does not fit: the caller must not read stale pointers */
  wasi_args_get((i32)(unsigned long)g_arg_ptrs, (i32)(unsigned long)g_arg_buf);
  return argc;
}

static int arg_eq(int i, const char *s) {
  const char *a = (const char *)(unsigned long)g_arg_ptrs[i];
  while (*a && *s && *a == *s) {
    a++;
    s++;
  }
  return *a == *s;
}

static int arg_num(int i) {
  const char *a = (const char *)(unsigned long)g_arg_ptrs[i];
  int v = 0;
  while (*a >= '0' && *a <= '9')
    v = v * 10 + (*a++ - '0');
  return v;
}

static void print_len(const char *s, int l) {
  i32 iov[2];
  i32 n = 0;
  iov[0] = (i32)(unsigned long)s;
  iov[1] = l;
  wasi_fd_write(1, (i32)(unsigned long)iov, 1, (i32)(unsigned long)&n);
}

static void print(const char *s) { print_len(s, (int)strlen(s)); }

static void print_num(int v) {
  char buf[12];
  int i = 12;
  if (v == 0)
    buf[--i] = '0';
  while (v > 0) {
    buf[--i] = (char)('0' + v % 10);
    v /= 10;
  }
  print_len(buf + i, 12 - i);
}

/* non-blocking single char read, -1 if none */
static int key_read(void) {
  i32 iov[2] = {0, 0};
  i32 n = 0;
  u8 c = 0;
  iov[0] = (i32)(unsigned long)&c;
  iov[1] = 1;
  if (wasi_fd_read(0, (i32)(unsigned long)iov, 1, (i32)(unsigned long)&n) !=
          0 ||
      n != 1)
    return -1;
  return c;
}

static i64 now_ms(void) {
  i64 t = 0;
  wasi_clock_time_get(WASI_CLOCK_REALTIME, 1000000, (i32)(unsigned long)&t);
  return t / 1000000;
}

/* framebuffer: fb_map grows the linear memory by the fb size and returns its
 * byte offset; comes back as 0, or -1 after printing the failure */
static u8 *g_fb;
static u32 g_fb_w, g_fb_h;

static int fb_init(const char *app) {
  i32 off = moos_fb_map();
  if (off < 0) {
    print(app);
    print(": no framebuffer (moos.fb_map failed)\n");
    return -1;
  }
  g_fb = (u8 *)(unsigned long)(u32)off;
  i64 dims = moos_fb_dims();
  g_fb_w = (u32)(u64)(dims >> 32);
  g_fb_h = (u32)(u64)dims;
  return 0;
}

/* the app's grid arrays and border logic assume a sane cell count */
static int grid_ok(int gw, int gh, int maxgw, int maxgh) {
  return gw >= 8 && gh >= 8 && gw <= maxgw && gh <= maxgh;
}

/* fill one CELLxCELL grid cell with an 0x00RRGGBB pixel value */
#define COLOR_BG 0x00101418u

static void fill_cell(int cx, int cy, int cell, u32 color) {
  u32 *px = (u32 *)(g_fb + (u32)(cy * cell) * g_fb_w * 4);
  for (int y = 0; y < cell; y++)
    for (int x = 0; x < cell; x++)
      px[(u32)y * g_fb_w + (u32)(cx * cell + x)] = color;
}

/* clang may emit calls to these even with -nostdlib (zero-init etc.); an app
 * that never triggers one must not warn about the unused definition */
#define MOOS_WASM_MAYBE_UNUSED __attribute__((unused))
MOOS_WASM_MAYBE_UNUSED static void *memset(void *dst, int c, unsigned long n) {
  u8 *d = (u8 *)dst;
  for (unsigned long i = 0; i < n; i++)
    d[i] = (u8)c;
  return dst;
}
MOOS_WASM_MAYBE_UNUSED static void *memcpy(void *dst, const void *src,
                                           unsigned long n) {
  u8 *d = (u8 *)dst;
  const u8 *s = (const u8 *)src;
  for (unsigned long i = 0; i < n; i++)
    d[i] = s[i];
  return dst;
}
MOOS_WASM_MAYBE_UNUSED static void *memmove(void *dst, const void *src,
                                            unsigned long n) {
  u8 *d = (u8 *)dst;
  const u8 *s = (const u8 *)src;
  if (d < s)
    for (unsigned long i = 0; i < n; i++)
      d[i] = s[i];
  else
    for (unsigned long i = n; i > 0; i--)
      d[i - 1] = s[i - 1];
  return dst;
}
#endif /* MOOS_USER_WASM_COMMON_HH */
