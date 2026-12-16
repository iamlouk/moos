/* snake-wasm — snake rendering colored blocks to the virtio-gpu framebuffer
 * through the wasm "moos" host module (fb_map/fb_dims/fb_flush): fb_map grows
 * the linear memory by the fb size and returns its byte offset, pixels are
 * written with plain i32 stores, fb_flush pushes the frame to the display.
 *
 * Freestanding wasm32 (clang --target=wasm32-unknown-unknown -nostdlib, no
 * crt/libc); WASI preview1 imports for stdout/args/clock. argv "step N" runs
 * N deterministic input-free ticks and exits (for lit tests); no args runs
 * the interactive loop (wasd/hjkl to steer, q quits, clock-paced ticks). */

#include "../wasm-common.hh"

#define CELL 16 /* px per grid cell */
#define MAXLEN 128
#define TICK_MS 120
#define MAX_ARGS 8

static i32 arg_ptrs[MAX_ARGS];
static char arg_buf[256];

/* LE u32 pixels, 0x00RRGGBB */
#define COLOR_BG 0x00101418u
#define COLOR_FOOD 0x00e02020u
#define COLOR_BODY 0x001f9e2eu
#define COLOR_HEAD 0x0040ff50u

struct pt {
  int x, y;
};

static struct pt body[MAXLEN]; /* [0] = head */
static int len;
static struct pt dir;
static struct pt food;
static int score;

static u32 fb_w, fb_h;
static u8 *fb;     /* linear-memory offset of the framebuffer */
static int gw, gh; /* grid size in cells */

static u32 rng_state;
static u32 rng(void) {
  u32 x = rng_state;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return rng_state = x;
}

/* deterministic mode uses a fixed table so the run is reproducible */
static const struct pt step_food[] = {{8, 6}, {14, 6}, {20, 6}};
static int step_food_idx;
static int step_mode;

static void place_food(void) {
  if (step_mode &&
      step_food_idx < (int)(sizeof(step_food) / sizeof(*step_food))) {
    food = step_food[step_food_idx++];
    return;
  }
  for (;;) {
    struct pt p = {.x = (int)(rng() % (u32)(gw - 2)) + 1,
                   .y = (int)(rng() % (u32)(gh - 2)) + 1};
    int hit = 0;
    for (int i = 0; i < len; i++)
      if (body[i].x == p.x && body[i].y == p.y)
        hit = 1;
    if (!hit) {
      food = p;
      return;
    }
  }
}

static void fill_cell(int cx, int cy, u32 color) {
  u32 *px = (u32 *)(fb + (u32)(cy * CELL) * fb_w * 4);
  for (int y = 0; y < CELL; y++)
    for (int x = 0; x < CELL; x++)
      px[(u32)y * fb_w + (u32)(cx * CELL + x)] = color;
}

static void draw(void) {
  for (int gy = 0; gy < gh; gy++)
    for (int gx = 0; gx < gw; gx++) {
      u32 c = COLOR_BG;
      if (gx == food.x && gy == food.y)
        c = COLOR_FOOD;
      for (int i = 0; i < len; i++)
        if (body[i].x == gx && body[i].y == gy) {
          c = i == 0 ? COLOR_HEAD : COLOR_BODY;
          break;
        }
      fill_cell(gx, gy, c);
    }
  moos_fb_flush();
}

/* returns 1 = game over */
static int step(void) {
  struct pt nh = {.x = body[0].x + dir.x, .y = body[0].y + dir.y};
  int eat = nh.x == food.x && nh.y == food.y;
  if (nh.x < 0 || nh.x >= gw || nh.y < 0 || nh.y >= gh)
    return 1; /* wall */
  for (int i = 0; i < (eat ? len : len - 1); i++)
    if (body[i].x == nh.x && body[i].y == nh.y)
      return 1; /* self (tail cell is free unless growing) */
  int keep = (len < MAXLEN && eat) ? len : len - 1;
  memmove(body + 1, body, (unsigned long)keep * sizeof(*body));
  body[0] = nh;
  len = 1 + keep;
  if (eat) {
    score++;
    place_food();
  }
  return 0;
}

static void turn(struct pt d) {
  if (d.x != -dir.x || d.y != -dir.y) /* no 180-degree turns */
    dir = d;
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

static i64 now_ms(void);

/* key_read that briefly waits: ESC [ X arrives as one burst but the byte
 * ring can hand the bytes out one at a time (SMP) — don't lose the
 * sequence. Waits in poll-oneoff, not a spin. */
static int key_wait(void) {
  i64 deadline = now_ms() + 20;
  for (;;) {
    int c = key_read();
    if (c >= 0)
      return c;
    i64 now = now_ms();
    if (now >= deadline)
      return -1;
    poll_wait(deadline - now);
  }
}

/* returns true if a movement key was pressed (starts the game) */
static bool handle_key(int c) {
  if (c == 'q')
    wasi_proc_exit(0);
  if (c == 27) { /* ESC [ X = arrow keys */
    if (key_wait() != '[')
      return false;
    switch (key_wait()) {
    case 'A':
      c = 'w';
      break;
    case 'B':
      c = 's';
      break;
    case 'C':
      c = 'd';
      break;
    case 'D':
      c = 'a';
      break;
    default:
      return false;
    }
  }
  switch (c) {
  case 'w':
  case 'k':
    turn((struct pt){.x = 0, .y = -1});
    return true;
  case 's':
  case 'j':
    turn((struct pt){.x = 0, .y = 1});
    return true;
  case 'a':
  case 'h':
    turn((struct pt){.x = -1, .y = 0});
    return true;
  case 'd':
  case 'l':
    turn((struct pt){.x = 1, .y = 0});
    return true;
  default:
    return false;
  }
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

static void print(const char *s) {
  int l = 0;
  while (s[l])
    l++;
  print_len(s, l);
}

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

/* WASI entry point (the engine invokes "_start") */
extern "C" int _start(void) {
  i32 argc = 0, buf_size = 0;
  wasi_args_sizes_get((i32)(unsigned long)&argc, (i32)(unsigned long)&buf_size);
  if (argc > MAX_ARGS)
    argc = MAX_ARGS;
  wasi_args_get((i32)(unsigned long)arg_ptrs, (i32)(unsigned long)arg_buf);

  step_mode = argc >= 3 && arg_eq(1, "step");
  int steps = step_mode ? arg_num(2) : 0;

  i32 off = moos_fb_map();
  if (off < 0) {
    print("snake-wasm: no framebuffer (moos.fb_map failed)\n");
    return 1;
  }
  fb = (u8 *)(unsigned long)(u32)off;
  i64 dims = moos_fb_dims();
  fb_w = (u32)(u64)(dims >> 32);
  fb_h = (u32)(u64)dims;
  gw = (int)(fb_w / CELL);
  gh = (int)(fb_h / CELL);

  len = 3;
  body[0] = (struct pt){.x = 4, .y = 6};
  body[1] = (struct pt){.x = 3, .y = 6};
  body[2] = (struct pt){.x = 2, .y = 6};
  dir = (struct pt){.x = 1, .y = 0};
  rng_state = step_mode ? 42 : (u32)now_ms() | 1;
  place_food();

  if (step_mode) {
    for (int i = 0; i < steps; i++)
      if (step())
        break;
    draw();
    print("snake-wasm: stepped ");
    print_num(steps);
    print(" score ");
    print_num(score);
    print("\n");
    return 0;
  }

  draw(); /* first frame before the loop so the display is not black */
  print("snake-wasm: playing (arrow key to start, q quits)\n");
  bool started = false;
  bool over = false;
  /* pace by poll-oneoff: block until a key arrives (fd event) or the tick
   * clock fires (clock event) — no clock spin */
  while (!over) {
    i32 nev = poll_wait(TICK_MS);
    if (nev <= 0) { /* host-call error: bail out */
      over = true;
      break;
    }
    for (i32 i = 0; i < nev && !over; i++) {
      if (g_poll_events[i].userdata == POLL_SUB_FD) {
        int c = key_read();
        while (c >= 0) {
          if (handle_key(c))
            started = true; /* any key starts the movement */
          c = key_read();
        }
      } else if (g_poll_events[i].userdata == POLL_SUB_CLOCK && started) {
        if (step())
          over = true;
        else
          draw();
      }
    }
  }
  draw();
  print("snake-wasm: game over, score ");
  print_num(score);
  print("\n");
  return 0;
}
