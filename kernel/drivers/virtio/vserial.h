/* virtio-serial console channel. */
#ifndef VSERIAL_H
#define VSERIAL_H

#include "console.h"

/* probe dtb for a virtconsole; returns the console channel or NULL */
struct console *vserial_init(void);

#endif /* VSERIAL_H */
