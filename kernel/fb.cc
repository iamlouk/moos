/* Generic framebuffer: tries bochs-display (PCI) first, then virtio-gpu. */
#include "fb.hh"

#include "config.hh"
#include "console.hh"
#include "sched.hh" /* sleep_lock */
#include "shell.hh"
#if MOOSK_CFG_DRIVERS_GPU
#include "drivers/display/bochs-display.hh"
#include "drivers/virtio/vgpu.hh"
#include "printk.hh"
#include "util.hh"
#endif

namespace moos {

static sleep_lock fb_lock("fb");
/* cur/up are set once in fb_init (boot, single-threaded) and read-only
 * after, but flush/draw commands can now run concurrently with BKL-free
 * wasm guest host-calls (moos.fb_flush) on another hart — all accesses
 * after boot go under fb_lock. */
static struct fb cur MOOSK_GUARDED_BY(fb_lock);
static bool up MOOSK_GUARDED_BY(fb_lock);
#if MOOSK_CFG_DRIVERS_GPU
static bool use_bochs;
#endif

/* boot probe: single-threaded pre-scheduler context, fb_lock not needed
 * yet (and cur/up are only published here) */
int fb_init(void) MOOSK_NO_TSA {
#if MOOSK_CFG_DRIVERS_GPU
  if (hal::bochs_display::init() == 0) {
    struct hal::bochs_display::fb b;
    if (hal::bochs_display::get_fb(&b) == 0) {
      cur = {b.base, b.width, b.height, b.stride};
      up = true;
      use_bochs = true;
      return 0;
    }
  }
  if (hal::virtio_gpu::vgpu_init() == 0) {
    struct hal::virtio_gpu::vgpu_fb v;
    if (hal::virtio_gpu::vgpu_fb(&v) == 0) {
      cur = {v.base, v.width, v.height, v.stride};
      up = true;
      use_bochs = false;
      return 0;
    }
  }
#endif
  return -1;
}

/* read-only after the boot-time fb_init, but not under fb_lock: callers
 * may be in no-block contexts; the value never changes post-boot */
bool fb_available(void) MOOSK_NO_TSA { return up; }

int fb_get(struct fb *out) {
  moosk::guard<sleep_lock> g(&fb_lock);
  if (!up)
    return -1;
  *out = cur;
  return 0;
}

static int fb_flush_locked(void) MOOSK_REQUIRES(&fb_lock) {
  if (!up)
    return -1;
#if MOOSK_CFG_DRIVERS_GPU
  if (use_bochs)
    return hal::bochs_display::flush();
  return hal::virtio_gpu::vgpu_flush(0, 0, cur.width, cur.height);
#else
  return 0;
#endif
}

int fb_flush(void) {
  moosk::guard<sleep_lock> g(&fb_lock);
  return fb_flush_locked();
}

#if MOOSK_CFG_DRIVERS_GPU
/* hex parse (0x optional), 0 on success */
static int hex_parse(moosk::strref s, uint32_t *out) {
  if (s.size() >= 2 && s[0] == '0' && (s[1] == 'x' || s[1] == 'X'))
    s = s.slice(2);
  uint32_t v = 0;
  if (s.empty())
    return -1;
  for (unsigned i = 0; i < s.size(); i++) {
    uint32_t d;
    if (s[i] >= '0' && s[i] <= '9')
      d = (uint32_t)(s[i] - '0');
    else if (s[i] >= 'a' && s[i] <= 'f')
      d = (uint32_t)(s[i] - 'a' + 10);
    else if (s[i] >= 'A' && s[i] <= 'F')
      d = (uint32_t)(s[i] - 'A' + 10);
    else
      return -1;
    v = (v << 4) | d;
  }
  *out = v;
  return 0;
}

static void fb_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h,
                         uint32_t argb) MOOSK_REQUIRES(&fb_lock) {
  if (x >= cur.width || y >= cur.height)
    return;
  if (x + w > cur.width)
    w = cur.width - x;
  if (y + h > cur.height)
    h = cur.height - y;
  for (uint32_t j = 0; j < h; j++)
    for (uint32_t i = 0; i < w; i++)
      *(uint32_t *)(cur.base + (y + j) * cur.stride + (x + i) * 4) = argb;
}

static int cmd_fb_locked(struct console *con, int argc,
                         const moosk::strref *argv) MOOSK_REQUIRES(&fb_lock);

static int cmd_fb(struct console *con, int argc, const moosk::strref *argv) {
  moosk::guard<sleep_lock> g(&fb_lock);
  return cmd_fb_locked(con, argc, argv);
}

static int cmd_fb_locked(struct console *con, int argc,
                         const moosk::strref *argv) MOOSK_REQUIRES(&fb_lock) {
  if (!up) {
    sh_printf(con, "moosk: fb: no framebuffer device\n");
    return 0;
  }
  if (argc < 2) {
    sh_printf(con, "moosk: fb %ux%u stride %u base 0x%lx\n", cur.width, cur.height,
              cur.stride, (unsigned long)cur.base);
    return 0;
  }
  if (argv[1] == "clear" && argc >= 3) {
    uint32_t c;
    if (hex_parse(argv[2], &c))
      return 1;
    fb_fill_rect(0, 0, cur.width, cur.height, c);
    fb_flush_locked();
    sh_printf(con, "moosk: fb cleared 0x%08x\n", c);
    return 0;
  }
  if (argv[1] == "pixel" && argc >= 5) {
    uint32_t x, y, c;
    if (u32_parse(argv[2], &x) || u32_parse(argv[3], &y) || hex_parse(argv[4], &c))
      return 1;
    if (x < cur.width && y < cur.height)
      *(uint32_t *)(cur.base + y * cur.stride + x * 4) = c;
    return 0;
  }
  if (argv[1] == "rect" && argc >= 7) {
    uint32_t x, y, w, h, c;
    if (u32_parse(argv[2], &x) || u32_parse(argv[3], &y) || u32_parse(argv[4], &w) ||
        u32_parse(argv[5], &h) || hex_parse(argv[6], &c))
      return 1;
    fb_fill_rect(x, y, w, h, c);
    return 0;
  }
  if (argv[1] == "flush") {
    int rc = fb_flush_locked();
    sh_printf(con, "moosk: fb flush %s\n", rc ? "failed" : "ok");
    return rc;
  }
  sh_printf(con, "usage: fb [clear <argb> | pixel <x> <y> <argb> | "
                  "rect <x> <y> <w> <h> <argb> | flush]\n");
  return 1;
}
SHELL_CMD("fb", "framebuffer: info/clear/pixel/rect/flush", cmd_fb);
#endif

} /* namespace moos */
