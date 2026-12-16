/* snake — terminal UI game: exercises the poll/read/now_ms syscall set
 * (raw tty via console stdin, no busy waiting). "snake auto" plays a
 * fixed input-free run for the test suite; "snake" reads the keyboard
 * (wasd/hjkl + arrow keys). */
#include <stdbool.h>

#include <moosk/syscall.hh>
#include <moosk/tty.hh>

#include "userlib.hh"

#define W 32
#define H 12
#define MAXLEN 128
#define TICK_MS 100
#define AUTO_TICK_MS 20
#define KEY_BURST_MS 20 /* one ESC [ X key sequence */

struct pt {
  int x, y;
};

static struct pt body[MAXLEN]; /* [0] = head */
static int len;
static struct pt dir;
static struct pt food;
static int score;
static bool auto_mode;
static uint32_t rng_state;
static char frame[8192];

static uint32_t rng(void) {
  uint32_t x = rng_state;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return rng_state = x;
}

/* auto mode uses a fixed table so the run (and its score) is
 * deterministic; interactive mode spawns food anywhere free */
static const struct pt auto_food[] = {{8, 6}, {14, 6}};
static int auto_food_idx;

static void place_food(void) {
  if (auto_mode &&
      auto_food_idx < (int)(sizeof(auto_food) / sizeof(*auto_food))) {
    food = auto_food[auto_food_idx++];
    return;
  }
  for (;;) {
    struct pt p = {.x = (int)(rng() % (W - 2)) + 1,
                   .y = (int)(rng() % (H - 2)) + 1};
    bool hit = false;
    for (int i = 0; i < len; i++)
      if (body[i].x == p.x && body[i].y == p.y)
        hit = true;
    if (!hit) {
      food = p;
      return;
    }
  }
}

/* read one char if one arrives within the budget ms (no busy wait) */
static int key_read(long budget) {
  struct moosk_pollfd pfd = {.fd = 0, .events = MOOSK_POLLIN, .revents = 0};
  if (moosk_poll(&pfd, 1, budget) != 1)
    return -1;
  char c = 0; /* init: the read below is a syscall (analyzer FP) */
  if (moosk_read(0, &c, 1) != 1)
    return -1;
  return (unsigned char)c;
}

/* key_read within a deadline: ESC [ X can arrive one byte at a time (SMP), so
 * a non-blocking read alone can split the sequence */
static int key_wait(long budget) {
  long deadline = moosk_now_ms() + budget;
  for (;;) {
    long left = deadline - moosk_now_ms();
    int c = key_read(left < 0 ? 0 : left);
    if (c >= 0 || left < 0)
      return c;
  }
}

static void turn(struct pt d) {
  if (d.x != -dir.x || d.y != -dir.y) /* no 180-degree turns */
    dir = d;
}

static void handle_key(int c) {
  if (c == 'q')
    moosk_exit(0);
  if (c == 27) { /* ESC [ X = arrow keys */
    if (key_wait(KEY_BURST_MS) != '[')
      return;
    c = key_wait(KEY_BURST_MS);
    switch (c) {
    case 'A':
      c = 'k';
      break;
    case 'B':
      c = 'j';
      break;
    case 'C':
      c = 'l';
      break;
    case 'D':
      c = 'h';
      break;
    default:
      return;
    }
  }
  switch (c) {
  case 'w':
  case 'k':
    turn((struct pt){.x = 0, .y = -1});
    break;
  case 's':
  case 'j':
    turn((struct pt){.x = 0, .y = 1});
    break;
  case 'a':
  case 'h':
    turn((struct pt){.x = -1, .y = 0});
    break;
  case 'd':
  case 'l':
    turn((struct pt){.x = 1, .y = 0});
    break;
  default:
    break;
  }
}

static void draw(void) {
  char *p = frame;
  p += moosk_snprintf(p, (size_t)(frame + sizeof(frame) - p), TTY_CURSOR_HOME);
  for (int y = 0; y < H + 2; y++) {
    for (int x = 0; x < W + 2; x++) {
      char c = ' ';
      if (x == 0 || y == 0 || x == W + 1 || y == H + 1)
        c = '#';
      if (x >= 1 && x <= W && y >= 1 && y <= H) {
        if (x - 1 == food.x && y - 1 == food.y)
          c = '*';
        for (int i = 0; i < len; i++)
          if (body[i].x == x - 1 && body[i].y == y - 1) {
            c = i == 0 ? '@' : 'o';
            break;
          }
      }
      if ((size_t)(p - frame) >= sizeof(frame))
        __builtin_trap(); /* frame[] overflow */
      *p++ = c;
    }
    if ((size_t)(p - frame) + 2 > sizeof(frame))
      __builtin_trap(); /* frame[] overflow */
    *p++ = '\r';
    *p++ = '\n';
  }
  p += moosk_snprintf(p, (size_t)(frame + sizeof(frame) - p), "score: %d  \r\n",
                      score);
  moosk_write(1, frame, (size_t)(p - frame));
}

extern "C" int main(int argc, const moosk::strref *argv) {
  auto_mode = argc > 1 && argv[1] == "auto";
  rng_state = auto_mode ? 42 : (uint32_t)moosk_now_ms() | 1;

  len = 3;
  body[0] = (struct pt){.x = 4, .y = 6};
  body[1] = (struct pt){.x = 3, .y = 6};
  body[2] = (struct pt){.x = 2, .y = 6};
  dir = (struct pt){.x = 1, .y = 0};
  place_food();

  moosk_write(1, TTY_CLEAR_SCREEN TTY_CURSOR_HIDE,
              sizeof(TTY_CLEAR_SCREEN TTY_CURSOR_HIDE) - 1);

  bool over = false;
  while (!over) {
    draw();
    if (auto_mode) {
      struct moosk_pollfd pfd = {.fd = 0, .events = MOOSK_POLLIN, .revents = 0};
      moosk_poll(&pfd, 1, AUTO_TICK_MS); /* tick; input ignored */
    } else {
      int c = key_read(TICK_MS);
      while (c >= 0) { /* drain everything else without waiting */
        handle_key(c);
        c = key_read(0);
      }
    }

    struct pt nh = {.x = body[0].x + dir.x, .y = body[0].y + dir.y};
    bool eat = nh.x == food.x && nh.y == food.y;
    if (nh.x < 0 || nh.x >= W || nh.y < 0 || nh.y >= H)
      break; /* wall */
    for (int i = 0; i < (eat ? len : len - 1); i++)
      if (body[i].x == nh.x && body[i].y == nh.y)
        over = true; /* self (tail cell is free unless growing) */
    if (over)
      break;
    int keep = (len < MAXLEN && eat) ? len : len - 1;
    memmove(body + 1, body, (size_t)keep * sizeof(*body));
    body[0] = nh;
    len = 1 + keep;
    if (eat) {
      score++;
      place_food();
    }
  }

  moosk_write(1, TTY_CURSOR_SHOW, sizeof(TTY_CURSOR_SHOW) - 1);
  moosk_printf("GAME OVER - score: %d\n", score);
  return 0;
}
