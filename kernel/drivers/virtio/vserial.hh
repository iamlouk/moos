/* virtio-serial console channel. */
#ifndef VSERIAL_H
#define VSERIAL_H

#include "console.hh"
namespace moos {
namespace hal {
namespace virtio_serial {

/* probe dtb for a virtconsole; returns the console channel or NULL */
struct console *vserial_init(void);

#endif /* VSERIAL_H */
} /* namespace virtio_serial */
} /* namespace hal */
} /* namespace moos */
