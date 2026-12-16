/* snake-wasm — snake as colored blocks on the virtio-gpu framebuffer, through
 * the wasm "moos" host module (fb_map/fb_dims/fb_flush; see wasm-common.hh).
 * argv "step N" runs N deterministic input-free ticks and exits (lit tests);
 * no args runs the interactive loop (wasd/hjkl, q quits, clock-paced ticks). */

#include "../wasm-common.hh"

#define CELL 16 /* px per grid cell */
#define MAXLEN 128
#define TICK_MS 120

/* LE u32 pixels, 0x00RRGGBB */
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
      fill_cell(gx, gy, CELL, c);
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

/* key_read that briefly waits: ESC [ X can arrive one byte at a time (SMP),
 * and the wait is a poll-oneoff sleep, not a spin. */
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

/* WASI entry point (the engine invokes "_start") */
extern "C" int _start(void) {
  i32 argc = args_init();
  if (argc < 0) {
    print("snake-wasm: argv does not fit\n");
    return 1;
  }
  if (fb_init()) {
    print("snake-wasm: no framebuffer (moos.fb_map failed)\n");
    return 1;
  }
  step_mode = argc >= 3 && arg_eq(1, "step");
  int steps = step_mode ? arg_num(2) : 0;

  gw = (int)(g_fb_w / CELL);
  gh = (int)(g_fb_h / CELL);
  if (!grid_ok(gw, gh, MAXLEN, MAXLEN)) {
    print("snake-wasm: fb too small or too big\n");
    return 1;
  }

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
  /* poll-oneoff: block on a key (fd event) or the tick clock, never spin */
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
