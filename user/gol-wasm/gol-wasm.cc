/* gol-wasm — Conway's Game of Life on the virtio-gpu framebuffer, same path as
 * snake-wasm (see wasm-common.hh). The initial pattern is a fixed block, a
 * blinker and a glider with no RNG, so "step N" is reproducible: argv
 * "step N" runs N generations input-free and exits (lit tests), no args runs
 * the interactive loop (q quits, space pauses, r resets). */

#include "../wasm-common.hh"

#define CELL 8 /* px per grid cell */
#define MAXGW 128
#define MAXGH 128
#define PAUSED_WAIT_MS 3600000 /* 1 h: while paused only keys are awaited */
#define TICK_MS 150

/* LE u32 pixels, 0x00RRGGBB */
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

static void draw(void) {
  for (int gy = 0; gy < gh; gy++)
    for (int gx = 0; gx < gw; gx++)
      fill_cell(gx, gy, CELL, cur[gy * gw + gx] ? COLOR_ALIVE : COLOR_BG);
  moos_fb_flush();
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
  i32 argc = args_init();
  if (argc < 0) {
    print("gol-wasm: argv does not fit\n");
    return 1;
  }
  if (fb_init()) {
    print("gol-wasm: no framebuffer (moos.fb_map failed)\n");
    return 1;
  }
  int step_mode = argc >= 3 && arg_eq(1, "step");
  int steps = step_mode ? arg_num(2) : 0;

  gw = (int)(g_fb_w / CELL);
  gh = (int)(g_fb_h / CELL);
  if (!grid_ok(gw, gh, MAXGW, MAXGH)) {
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
  /* poll-oneoff: block on a key (fd event) or the tick clock, never spin */
  for (;;) {
    i64 now = now_ms();
    i64 remaining = paused ? PAUSED_WAIT_MS : last + TICK_MS - now;
    if (remaining < 0)
      remaining = 0;
    i32 nev = poll_wait(remaining);
    if (nev <= 0)
      break; /* host-call error: bail out */
    for (i32 i = 0; i < nev; i++) {
      if (g_poll_events[i].userdata != POLL_SUB_FD)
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
