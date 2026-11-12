/* Generic framebuffer: vgpu or bochs-display backend, whichever probes. */
#ifndef FB_HH
#define FB_HH

#include <stdint.h>

namespace moos {

struct fb {
  uint8_t *base;
  uint32_t width, height, stride;
};

int fb_init(void);          /* probe backends, 0 = one is up */
bool fb_available(void);
int fb_get(struct fb *out); /* 0 on success */
int fb_flush(void);         /* push frame to host display */

} /* namespace moos */

#endif /* FB_HH */
