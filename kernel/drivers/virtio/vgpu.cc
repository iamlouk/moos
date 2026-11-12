/* virtio-gpu (device id 16), 2D framebuffer. One control virtqueue, all
 * commands synchronous via vq_xfer (BKL serializes: single in-flight is
 * enough, same as vblk). Init: GET_DISPLAY_INFO -> CREATE_RESOURCE_2D ->
 * ATTACH_BACKING (one sg entry per backing page) -> SET_SCANOUT, then one
 * initial TRANSFER_TO_HOST_2D + RESOURCE_FLUSH so the host shows the fb.
 * Pixel format B8G8R8X8: a little-endian u32 0x00RRGGBB. */
#include <stdbool.h>
#include <stdint.h>

#include "moosk/string.hh"

#include "virtio.hh"
#include "vgpu.hh"

#include "../../hal.hh"
#include "../../mm.hh"
#include "../../printk.hh"
#include "../../sched.hh"
#include "../../shell.hh"
#include "../../trap.hh"
#include "../../util.hh"

/* from <linux/virtio_gpu.h> + <linux/virtio_ids.h> */
#define VIRTIO_ID_GPU 16

#define VIRTIO_GPU_CMD_GET_DISPLAY_INFO 0x0100
#define VIRTIO_GPU_CMD_RESOURCE_CREATE_2D 0x0101
#define VIRTIO_GPU_CMD_SET_SCANOUT 0x0103
#define VIRTIO_GPU_CMD_RESOURCE_FLUSH 0x0104
#define VIRTIO_GPU_CMD_TRANSFER_TO_HOST_2D 0x0105
#define VIRTIO_GPU_CMD_RESOURCE_ATTACH_BACKING 0x0106

#define VIRTIO_GPU_RESP_OK_NODATA 0x1100
#define VIRTIO_GPU_RESP_OK_DISPLAY_INFO 0x1101
#define VIRTIO_GPU_RESP_ERR_UNSPEC 0x1200

#define VIRTIO_GPU_FORMAT_B8G8R8X8_UNORM 2
#define VIRTIO_GPU_MAX_SCANOUTS 16

#define VGPU_QUEUE_SIZE 32
#define VGPU_RESOURCE_ID 1
#define VGPU_BYTES_PER_PIXEL 4
#define VGPU_FALLBACK_WIDTH 640
#define VGPU_FALLBACK_HEIGHT 480

struct virtio_gpu_ctrl_hdr {
  uint32_t type;
  uint32_t flags;
  uint64_t fence_id;
  uint32_t ctx_id;
  uint8_t ring_idx;
  uint8_t padding[3];
} __attribute__((packed));

struct virtio_gpu_rect {
  uint32_t x, y, width, height;
} __attribute__((packed));

struct virtio_gpu_display_one {
  struct virtio_gpu_rect r;
  uint32_t enabled;
  uint32_t flags;
} __attribute__((packed));

struct virtio_gpu_resp_display_info {
  struct virtio_gpu_ctrl_hdr hdr;
  struct virtio_gpu_display_one pmodes[VIRTIO_GPU_MAX_SCANOUTS];
} __attribute__((packed));

struct virtio_gpu_resource_create_2d {
  struct virtio_gpu_ctrl_hdr hdr;
  uint32_t resource_id;
  uint32_t format;
  uint32_t width;
  uint32_t height;
} __attribute__((packed));

struct virtio_gpu_set_scanout {
  struct virtio_gpu_ctrl_hdr hdr;
  struct virtio_gpu_rect r;
  uint32_t scanout_id;
  uint32_t resource_id;
} __attribute__((packed));

struct virtio_gpu_resource_flush {
  struct virtio_gpu_ctrl_hdr hdr;
  struct virtio_gpu_rect r;
  uint32_t resource_id;
  uint32_t padding;
} __attribute__((packed));

struct virtio_gpu_transfer_to_host_2d {
  struct virtio_gpu_ctrl_hdr hdr;
  struct virtio_gpu_rect r;
  uint64_t offset;
  uint32_t resource_id;
  uint32_t padding;
} __attribute__((packed));

struct virtio_gpu_mem_entry {
  uint64_t addr;
  uint32_t length;
  uint32_t padding;
} __attribute__((packed));

struct virtio_gpu_attach_backing {
  struct virtio_gpu_ctrl_hdr hdr;
  uint32_t resource_id;
  uint32_t nr_entries;
  /* followed by nr_entries virtio_gpu_mem_entry */
} __attribute__((packed));

namespace moos {
namespace hal {
namespace virtio_gpu {

static struct virtio::virtio_dev dev;
static struct virtio::virtqueue q;
static struct virtio::virtio_loc loc;
static struct vgpu_fb fb;
static bool ready;

static void hdr_init(struct virtio_gpu_ctrl_hdr *h, uint32_t type) {
  memset(h, 0, sizeof(*h));
  h->type = type;
}

/* one synchronous control command; resp must hold at least a ctrl_hdr */
static int gpu_cmd(void *req, uint32_t req_len, void *resp,
                   uint32_t resp_cap, uint32_t expect_resp) {
  uint32_t resp_len = 0;
  if (virtio::vq_xfer(&q, req, req_len, resp, resp_cap, &resp_len))
    return -1;
  struct virtio_gpu_ctrl_hdr *rh = (struct virtio_gpu_ctrl_hdr *)resp;
  if (rh->type != expect_resp) {
    pr_err("vgpu: cmd 0x%x -> resp 0x%x\n", ((struct virtio_gpu_ctrl_hdr *)req)->type,
           rh->type);
    return -1;
  }
  return 0;
}

bool vgpu_available(void) { return ready; }

int vgpu_fb(struct vgpu_fb *out) {
  if (!ready)
    return -1;
  *out = fb;
  return 0;
}

int vgpu_flush(uint32_t x, uint32_t y, uint32_t w, uint32_t h) {
  if (!ready)
    return -1;
  if (x >= fb.width || y >= fb.height)
    return -1;
  if (x + w > fb.width)
    w = fb.width - x;
  if (y + h > fb.height)
    h = fb.height - y;
  struct virtio_gpu_transfer_to_host_2d t;
  hdr_init(&t.hdr, VIRTIO_GPU_CMD_TRANSFER_TO_HOST_2D);
  t.r = {x, y, w, h};
  t.offset = 0;
  t.resource_id = VGPU_RESOURCE_ID;
  t.padding = 0;
  struct virtio_gpu_ctrl_hdr resp;
  if (gpu_cmd(&t, sizeof(t), &resp, sizeof(resp), VIRTIO_GPU_RESP_OK_NODATA))
    return -1;
  struct virtio_gpu_resource_flush f;
  hdr_init(&f.hdr, VIRTIO_GPU_CMD_RESOURCE_FLUSH);
  f.r = {x, y, w, h};
  f.resource_id = VGPU_RESOURCE_ID;
  f.padding = 0;
  return gpu_cmd(&f, sizeof(f), &resp, sizeof(resp), VIRTIO_GPU_RESP_OK_NODATA);
}

/* hex parse (0x optional), 0 on success */
static int hex_parse(const char *s, uint32_t *out) {
  if (s[0] == '0' && (s[1] == 'x' || s[1] == 'X'))
    s += 2;
  uint32_t v = 0;
  if (!*s)
    return -1;
  for (; *s; s++) {
    uint32_t d;
    if (*s >= '0' && *s <= '9')
      d = (uint32_t)(*s - '0');
    else if (*s >= 'a' && *s <= 'f')
      d = (uint32_t)(*s - 'a') + 10;
    else if (*s >= 'A' && *s <= 'F')
      d = (uint32_t)(*s - 'A') + 10;
    else
      return -1;
    v = v * 16 + d;
  }
  *out = v;
  return 0;
}

static void fb_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h,
                         uint32_t argb) {
  if (x >= fb.width || y >= fb.height)
    return;
  if (x + w > fb.width)
    w = fb.width - x;
  if (y + h > fb.height)
    h = fb.height - y;
  for (uint32_t j = 0; j < h; j++)
    for (uint32_t i = 0; i < w; i++)
      *(uint32_t *)(fb.base + (y + j) * fb.stride + (x + i) * VGPU_BYTES_PER_PIXEL) =
          argb;
}

static int cmd_fb(struct console *con, int argc, const char *const *argv) {
  if (!ready) {
    sh_printf(con, "moosk: fb: no virtio-gpu device\n");
    return 0;
  }
  if (argc < 2) {
    sh_printf(con, "moosk: fb %ux%u stride %u base 0x%lx\n", fb.width, fb.height,
              fb.stride, (unsigned long)fb.base);
    return 0;
  }
  if (!strcmp(argv[1], "clear") && argc >= 3) {
    uint32_t c;
    if (hex_parse(argv[2], &c))
      return 1;
    fb_fill_rect(0, 0, fb.width, fb.height, c);
    vgpu_flush(0, 0, fb.width, fb.height);
    sh_printf(con, "moosk: fb cleared 0x%08x\n", c);
    return 0;
  }
  if (!strcmp(argv[1], "pixel") && argc >= 5) {
    uint32_t x, y, c;
    if (u32_parse(argv[2], &x) || u32_parse(argv[3], &y) || hex_parse(argv[4], &c))
      return 1;
    if (x < fb.width && y < fb.height)
      *(uint32_t *)(fb.base + y * fb.stride + x * VGPU_BYTES_PER_PIXEL) = c;
    return 0;
  }
  if (!strcmp(argv[1], "rect") && argc >= 7) {
    uint32_t x, y, w, h, c;
    if (u32_parse(argv[2], &x) || u32_parse(argv[3], &y) || u32_parse(argv[4], &w) ||
        u32_parse(argv[5], &h) || hex_parse(argv[6], &c))
      return 1;
    fb_fill_rect(x, y, w, h, c);
    return 0;
  }
  if (!strcmp(argv[1], "flush")) {
    int rc = vgpu_flush(0, 0, fb.width, fb.height);
    sh_printf(con, "moosk: fb flush %s\n", rc ? "failed" : "ok");
    return rc;
  }
  sh_printf(con, "usage: fb [clear <argb> | pixel <x> <y> <argb> | "
                  "rect <x> <y> <w> <h> <argb> | flush]\n");
  return 1;
}
SHELL_CMD("fb", "virtio-gpu framebuffer: info/clear/pixel/rect/flush", cmd_fb);

int vgpu_init(void) {
  if (ready)
    return 0;
  if (virtio::virtio_find(VIRTIO_ID_GPU, &loc))
    return -1;
  if (virtio::virtio_dev_init(&dev, &loc, VIRTIO_F_VERSION_1))
    return -1;
  if (virtio::virtio_queue_init(&dev, 0, &q, VGPU_QUEUE_SIZE))
    return -1;

  /* display info: first enabled scanout, else the 640x480 fallback */
  struct virtio_gpu_ctrl_hdr di_req;
  hdr_init(&di_req, VIRTIO_GPU_CMD_GET_DISPLAY_INFO);
  static struct virtio_gpu_resp_display_info di_resp;
  if (gpu_cmd(&di_req, sizeof(di_req), &di_resp, sizeof(di_resp),
              VIRTIO_GPU_RESP_OK_DISPLAY_INFO))
    return -1;
  uint32_t w = VGPU_FALLBACK_WIDTH, h = VGPU_FALLBACK_HEIGHT;
  for (unsigned i = 0; i < VIRTIO_GPU_MAX_SCANOUTS; i++) {
    if (di_resp.pmodes[i].enabled) {
      w = di_resp.pmodes[i].r.width;
      h = di_resp.pmodes[i].r.height;
      break;
    }
  }
  if (!w || !h)
    return -1;

  /* the fb must be one linear VA range (guests write pixels directly), so
   * the backing is a single physically contiguous run -> one sg entry */
  size_t fb_size = (size_t)w * h * VGPU_BYTES_PER_PIXEL;
  size_t npages = (fb_size + hal::page_size - 1) / hal::page_size;
  fb.base = (uint8_t *)mm_pages_alloc_contig(npages);
  if (!fb.base) {
    pr_err("vgpu: no contiguous %zu pages for the fb\n", npages);
    return -1;
  }
  struct virtio_gpu_mem_entry entry;
  entry.addr = (uintptr_t)fb.base;
  entry.length = (uint32_t)fb_size;
  entry.padding = 0;
  const unsigned nr_entries = 1;

  struct virtio_gpu_resource_create_2d c2d;
  hdr_init(&c2d.hdr, VIRTIO_GPU_CMD_RESOURCE_CREATE_2D);
  c2d.resource_id = VGPU_RESOURCE_ID;
  c2d.format = VIRTIO_GPU_FORMAT_B8G8R8X8_UNORM;
  c2d.width = w;
  c2d.height = h;
  struct virtio_gpu_ctrl_hdr resp;
  if (gpu_cmd(&c2d, sizeof(c2d), &resp, sizeof(resp), VIRTIO_GPU_RESP_OK_NODATA))
    return -1;

  /* attach backing: hdr + resource_id + nr_entries + entries in one buffer */
  uint32_t ab_len =
      sizeof(struct virtio_gpu_attach_backing) + sizeof(entry);
  struct virtio_gpu_attach_backing *ab =
      (struct virtio_gpu_attach_backing *)mm_alloc(ab_len, 8);
  if (!ab)
    return -1;
  hdr_init(&ab->hdr, VIRTIO_GPU_CMD_RESOURCE_ATTACH_BACKING);
  ab->resource_id = VGPU_RESOURCE_ID;
  ab->nr_entries = nr_entries;
  memcpy((uint8_t *)ab + sizeof(*ab), &entry, sizeof(entry));
  int rc = gpu_cmd(ab, ab_len, &resp, sizeof(resp), VIRTIO_GPU_RESP_OK_NODATA);
  mm_free(ab);
  if (rc)
    return -1;

  struct virtio_gpu_set_scanout ss;
  hdr_init(&ss.hdr, VIRTIO_GPU_CMD_SET_SCANOUT);
  ss.r = {0, 0, w, h};
  ss.scanout_id = 0;
  ss.resource_id = VGPU_RESOURCE_ID;
  if (gpu_cmd(&ss, sizeof(ss), &resp, sizeof(resp), VIRTIO_GPU_RESP_OK_NODATA))
    return -1;

  fb.width = w;
  fb.height = h;
  fb.stride = w * VGPU_BYTES_PER_PIXEL;
  memset(fb.base, 0, fb_size);

  ready = true;
  if (virtio::virtio_irq_init(&dev, loc.irq))
    return -1;
  irq_enable(loc.irq);
  vgpu_flush(0, 0, w, h);
  pr_info("vgpu: %ux%u fb at 0x%lx\n", w, h, (unsigned long)fb.base);
  return 0;
}

} /* namespace virtio_gpu */
} /* namespace hal */
} /* namespace moos */
