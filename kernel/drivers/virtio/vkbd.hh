/* virtio-input keyboard (virtio-keyboard): EV_KEY events from the eventq
 * are decoded to bytes and injected into the boot console input ring. */
#ifndef VKBD_HH
#define VKBD_HH

namespace moos {
namespace hal {
namespace virtio_kbd {

/* probe + bring up; 0 = up (also when no device: returns -1) */
int vkbd_init(void);

} /* namespace virtio_kbd */
} /* namespace hal */
} /* namespace moos */

#endif /* VKBD_HH */
