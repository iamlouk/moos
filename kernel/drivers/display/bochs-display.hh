/* bochs-display (PCI 1234:1111): VBE-mode framebuffer on aarch64 virt
 * PCIe ECAM. Much simpler than virtio-gpu: no virtqueues, just BAR0 =
 * linear fb + BAR2 VBE index/data registers. Used as a fallback when
 * the virtio-gpu host display is broken (macOS 26+ cocoa black window). */
#ifndef BOCHS_DISPLAY_HH
#define BOCHS_DISPLAY_HH

#include <stdint.h>

namespace moos {
namespace hal {
namespace bochs_display {

struct fb {
  uint8_t *base;
  uint32_t width, height, stride;
};

bool available(void);
int get_fb(struct fb *out); /* 0 on success */
/* bochs-display writes go straight to the host-visible vram, no flush needed */
inline int flush(void) { return 0; }

int init(void);

} /* namespace bochs_display */
} /* namespace hal */
} /* namespace moos */

#endif /* BOCHS_DISPLAY_HH */
