/* virtio-gpu (device id 16), 2D only: exposes the scanout resource's backing
 * store as a linear XRGB8888 framebuffer. Pixels are written directly into
 * the backing; vgpu_flush() pushes a region to the host display. */
#ifndef VGPU_H
#define VGPU_H

#include <stdint.h>

namespace moos {
namespace hal {
namespace virtio_gpu {

struct vgpu_fb {
  uint8_t *base;   /* kernel VA of the backing store, XRGB8888 LE pixels */
  uint32_t width;  /* pixels */
  uint32_t height; /* pixels */
  uint32_t stride; /* bytes per row = width * 4 */
};

bool vgpu_available(void);
int vgpu_fb(struct vgpu_fb *out); /* 0 on success */
/* transfer a region of the backing store to the host + flush the scanout */
int vgpu_flush(uint32_t x, uint32_t y, uint32_t w, uint32_t h);

int vgpu_init(void);

} /* namespace virtio_gpu */
} /* namespace hal */
} /* namespace moos */

#endif /* VGPU_H */
