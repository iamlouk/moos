/* host-console — the host runner's console device (kernel side).
 * A PL011-register-compatible MMIO device at the dtb node's base; the host
 * runner (the moos-host process) emulates it onto host stdin/stdout.
 * DTB-gated via compatible "moos,host-console" and config-gated via
 * drivers.uart_host_console, so the same kernel binary boots under QEMU
 * (PL011 node) and in host userspace (this node) unchanged. */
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
