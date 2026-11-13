// config.hh — kernel view of the dhall target config.
// The MOOSK_CFG_* macros come from the generated config.def
// (build/<CONFIG>/config.def, rendered by `dhall text` from configs/*.dhall).
#pragma once

#include "moosk.hh" /* size_t, moosk::strref (used by config.def) */
#include "config.def"

namespace moos::cfg {

inline constexpr const char *arch = MOOSK_CFG_ARCH;
inline constexpr bool debug = MOOSK_CFG_DEBUG;

/* sched */
inline constexpr unsigned sched_tick_hz = MOOSK_CFG_SCHED_TICK_HZ;
inline constexpr unsigned sched_tick_ms = 1000 / sched_tick_hz;

/* drivers (fine-grained link switches) */
inline constexpr bool drivers_uart_ns16550a = MOOSK_CFG_DRIVERS_UART_NS16550A;
inline constexpr bool drivers_uart_ns16550a_pio =
    MOOSK_CFG_DRIVERS_UART_NS16550A_PIO;
inline constexpr bool drivers_uart_pl011 = MOOSK_CFG_DRIVERS_UART_PL011;
inline constexpr bool drivers_virtio = MOOSK_CFG_DRIVERS_VIRTIO;
inline constexpr bool drivers_virtio_mmio = MOOSK_CFG_DRIVERS_VIRTIO_MMIO;
inline constexpr bool drivers_virtio_pci = MOOSK_CFG_DRIVERS_VIRTIO_PCI;
inline constexpr bool drivers_vserial = MOOSK_CFG_DRIVERS_VSERIAL;
inline constexpr bool drivers_p9 = MOOSK_CFG_DRIVERS_P9;

/* ---- runtime-tunable registry (kernel/config.cc) ----
 *
 * Entries reference live kernel variables ("sec.name" naming); set/get
 * take the full dotted name and parse/validate against the entry's type
 * and range. Returns 0 or -MOOSK_ENOENT/-MOOSK_EINVAL/-MOOSK_ERANGE.
 */
struct rt_entry {
  moosk::strref sec;
  moosk::strref name;
  moosk::strref desc;
  int type; /* C_INT / C_BOOL / C_TEXT */
  void *ptr;
  long min, max;   /* C_INT range check */
  size_t text_cap; /* C_TEXT storage size */
};

enum { C_INT = 1, C_BOOL, C_TEXT };

const struct rt_entry *rt_first(void);
const struct rt_entry *rt_end(void);
int rt_set(moosk::strref sec_dot_name, moosk::strref value);
/* renders the current value into out; returns its length or -MOOSK_E* */
long rt_get(moosk::strref sec_dot_name, char *out, size_t cap);

} // namespace moos::cfg
