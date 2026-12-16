/* host-console — the host runner's console device (kernel side): a
 * PL011-register-compatible MMIO device that the moos-host process emulates
 * onto stdin/stdout. DTB-gated ("moos,host-console") and config-gated
 * (drivers.uart_host_console), so the same kernel binary boots under QEMU
 * (PL011 node) and in host userspace (this node). */
#ifndef HOST_CONSOLE_HH
#define HOST_CONSOLE_HH

#include <stdint.h>

#include "console.hh"
namespace moos {
namespace hal {
namespace host_console {

extern const struct uart_ops host_console_uart_ops;

} /* namespace host_console */
} /* namespace hal */
} /* namespace moos */

#endif /* HOST_CONSOLE_HH */
