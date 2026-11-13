/* virtio-rng driver interface (drivers/virtio/vrng.cc). */
#ifndef VRNG_HH
#define VRNG_HH

#include <stdbool.h>
#include <stdint.h>

#include "moosk/attrs.hh"

namespace moos {
namespace hal {
namespace virtio_rng {

/* probe + bring up the virtio-rng device; 0 on success, -1 if absent */
int vrng_init(void);
bool vrng_available(void);
/* read len bytes of entropy; blocks in task context until pooled */
void vrng_read(uint8_t *out, uint32_t len) MOOSK_MAY_BLOCK;

} /* namespace virtio_rng */
} /* namespace hal */
} /* namespace moos */

#endif /* VRNG_HH */
