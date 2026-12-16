/* gol-wasm — Conway's Game of Life on the virtio-gpu framebuffer through the
 * wasm "moos" host module (fb_map/fb_dims/fb_flush), same rendering path as
 * snake-wasm: fb_map grows the linear memory by the fb size and returns its
 * byte offset, pixels are written with plain i32 stores, fb_flush pushes
 * the frame to the display.
 *
 * Fully deterministic: the initial pattern is a fixed set of cells (a block,
 * a blinker, a glider), no RNG anywhere, so "step N" is reproducible. argv
 * "step N" runs N generations input-free and exits (for lit tests); no args
 * runs the interactive loop (q quits, space pauses, r resets, clock-paced
 * ticks).
 *
 * Freestanding wasm32 (clang --target=wasm32-unknown-unknown -nostdlib, no
 * crt/libc); WASI preview1 imports for stdout/args/clock plus wasi:io/poll
 * poll-oneoff for key/tick pacing. */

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
#define POLL_SUB_FD 1          /* userdata tag of the stdin subscription */
#define POLL_SUB_CLOCK 2       /* userdata tag of the clock subscription */
#define PAUSED_WAIT_MS 3600000 /* 1 h: while paused only keys are awaited */

static struct poll_sub g_subs[2];
static struct poll_event g_events[2];

/* block in wasi:io/poll poll-oneoff until stdin is readable or timeout_ms
 * elapses; returns the event count (>= 1) with g_events[] filled, or -1 on
 * a host-call error */
static i32 poll_wait(i64 timeout_ms) {
  g_subs[0].userdata = POLL_SUB_FD;
  g_subs[0].kind = POLL_KIND_FD_READ;
  g_subs[0].u.fd = 0;
  g_subs[1].userdata = POLL_SUB_CLOCK;
  g_subs[1].kind = POLL_KIND_CLOCK;
  g_subs[1].u.clock_id = POLL_CLOCK_MONOTONIC;
  g_subs[1].timeout = (u64)timeout_ms * 1000000ull;
  i32 nev = 0;
  if (wasi2_poll_oneoff((i32)(unsigned long)&g_subs,
                        (i32)(unsigned long)&g_events, 2,
                        (i32)(unsigned long)&nev) != 0)
    return -1;
  return nev;
}

/* clang may emit calls to these even with -nostdlib (zero-init etc.) */
void *memset(void *dst, int c, unsigned long n) {
  u8 *d = (u8 *)dst;
  for (unsigned long i = 0; i < n; i++)
    d[i] = (u8)c;
  return dst;
}
void *memcpy(void *dst, const void *src, unsigned long n) {
  u8 *d = (u8 *)dst;
  const u8 *s = (const u8 *)src;
  for (unsigned long i = 0; i < n; i++)
    d[i] = s[i];
  return dst;
}
extern "C" unsigned long strlen(const char *s) {
  unsigned long n = 0;
  while (s[n])
    n++;
  return n;
}

#define CELL 8 /* px per grid cell */
#define MAXGW 128
#define MAXGH 128
#define TICK_MS 150
#define MAX_ARGS 8

static i32 arg_ptrs[MAX_ARGS];
static char arg_buf[256];

/* LE u32 pixels, 0x00RRGGBB */
#define COLOR_BG 0x00101418u
#define COLOR_ALIVE 0x00ffb040u

/* fixed initial pattern (grid cells), see tests/kernel/gol.test */
static const struct {
  int x, y;
} seed[] = {
    {2, 2},   {3, 2},   {2, 3},   {3, 3},             /* block (still life) */
    {8, 2},   {8, 3},   {8, 4},                       /* blinker (period 2) */
    {21, 10}, {22, 11}, {20, 12}, {21, 12}, {22, 12}, /* glider */
};

static u8 cur[MAXGW * MAXGH];
static u8 nxt[MAXGW * MAXGH];
static u32 fb_w, fb_h;
static u8 *fb;     /* linear-memory offset of the framebuffer */
static int gw, gh; /* grid size in cells */
static int gen;

static void set_cell(int x, int y, u8 v) { cur[y * gw + x] = v; }

static void init_pattern(void) {
  memset(cur, 0, sizeof(cur));
  for (unsigned long i = 0; i < sizeof(seed) / sizeof(*seed); i++)
    set_cell(seed[i].x, seed[i].y, 1);
  gen = 0;
}

/* toroidal grid */
static int neighbors(int x, int y) {
  int n = 0;
  for (int dy = -1; dy <= 1; dy++)
    for (int dx = -1; dx <= 1; dx++) {
      if (!dx && !dy)
        continue;
      int nx = (x + dx + gw) % gw;
      int ny = (y + dy + gh) % gh;
      n += cur[ny * gw + nx];
    }
  return n;
}

static void generation(void) {
  for (int y = 0; y < gh; y++)
    for (int x = 0; x < gw; x++) {
      int n = neighbors(x, y);
      u8 c = cur[y * gw + x];
      nxt[y * gw + x] = c ? (n == 2 || n == 3) : (n == 3);
    }
  memcpy(cur, nxt, (unsigned long)gw * (unsigned long)gh);
  gen++;
}

static int alive_count(void) {
  int n = 0;
  for (int i = 0; i < gw * gh; i++)
    n += cur[i];
  return n;
}

static void fill_cell(int cx, int cy, u32 color) {
  u32 *px = (u32 *)(fb + (u32)(cy * CELL) * fb_w * 4);
  for (int y = 0; y < CELL; y++)
    for (int x = 0; x < CELL; x++)
      px[(u32)y * fb_w + (u32)(cx * CELL + x)] = color;
}

static void draw(void) {
  for (int gy = 0; gy < gh; gy++)
    for (int gx = 0; gx < gw; gx++)
      fill_cell(gx, gy, cur[gy * gw + gx] ? COLOR_ALIVE : COLOR_BG);
  moos_fb_flush();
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
  wasi_clock_time_get(0, 1000000, (i32)(unsigned long)&t);
  return t / 1000000;
}

static void print_len(const char *s, int l) {
  i32 iov[2];
  i32 n = 0;
  iov[0] = (i32)(unsigned long)s;
  iov[1] = l;
  wasi_fd_write(1, (i32)(unsigned long)iov, 1, (i32)(unsigned long)&n);
}

static void print(const char *s) { print_len(s, (int)strlen(s)); }

static int arg_eq(int i, const char *s) {
  const char *a = (const char *)(unsigned long)arg_ptrs[i];
  while (*a && *s && *a == *s) {
    a++;
    s++;
  }
  return *a == *s;
}

static int arg_num(int i) {
  const char *a = (const char *)(unsigned long)arg_ptrs[i];
  int v = 0;
  while (*a >= '0' && *a <= '9')
    v = v * 10 + (*a++ - '0');
  return v;
}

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

static void print_stats(const char *what, int steps) {
  print("gol-wasm: ");
  print(what);
  print(" ");
  print_num(steps);
  print(" alive ");
  print_num(alive_count());
  print("\n");
}

/* WASI entry point (the engine invokes "_start") */
extern "C" int _start(void) {
  i32 argc = 0, buf_size = 0;
  wasi_args_sizes_get((i32)(unsigned long)&argc, (i32)(unsigned long)&buf_size);
  if (argc > MAX_ARGS)
    argc = MAX_ARGS;
  wasi_args_get((i32)(unsigned long)arg_ptrs, (i32)(unsigned long)arg_buf);

  int step_mode = argc >= 3 && arg_eq(1, "step");
  int steps = step_mode ? arg_num(2) : 0;

  i32 off = moos_fb_map();
  if (off < 0) {
    print("gol-wasm: no framebuffer (moos.fb_map failed)\n");
    return 1;
  }
  fb = (u8 *)(unsigned long)(u32)off;
  i64 dims = moos_fb_dims();
  fb_w = (u32)(u64)(dims >> 32);
  fb_h = (u32)(u64)dims;
  gw = (int)(fb_w / CELL);
  gh = (int)(fb_h / CELL);
  if (gw > MAXGW || gh > MAXGH || gw < 8 || gh < 8) {
    print("gol-wasm: fb too small or too big\n");
    return 1;
  }

  init_pattern();

  if (step_mode) {
    for (int i = 0; i < steps; i++)
      generation();
    draw();
    print_stats("stepped", steps);
    return 0;
  }

  draw(); /* first frame before the loop so the display is not black */
  print("gol-wasm: playing (q quits, space pauses, r resets)\n");
  int paused = 0;
  i64 last = now_ms();
  /* pace by poll-oneoff: block until a key arrives (fd event) or the tick
   * clock fires (clock event) — no clock spin */
  for (;;) {
    i64 now = now_ms();
    i64 remaining = paused ? PAUSED_WAIT_MS : last + TICK_MS - now;
    if (remaining < 0)
      remaining = 0;
    i32 nev = poll_wait(remaining);
    if (nev <= 0)
      break; /* host-call error: bail out */
    for (i32 i = 0; i < nev; i++) {
      if (g_events[i].userdata != POLL_SUB_FD)
        continue;
      int c = key_read();
      while (c >= 0) {
        if (c == 'q') {
          print("gol-wasm: quit at gen ");
          print_num(gen);
          print(" alive ");
          print_num(alive_count());
          print("\n");
          wasi_proc_exit(0);
        } else if (c == ' ')
          paused = !paused;
        else if (c == 'r') {
          init_pattern();
          draw();
        }
        c = key_read();
      }
    }
    if (!paused) {
      now = now_ms();
      if (now - last >= TICK_MS) {
        last = now;
        generation();
        draw();
      }
    }
  }
  return 0;
}
