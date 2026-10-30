// config.hh — kernel view of the dhall target config.
// The MOOSK_CFG_* macros come from the generated config.def
// (build/<CONFIG>/config.def, rendered by `dhall text` from configs/*.dhall).
#pragma once

#include "config.def"
#include "moosk.hh" /* size_t */

namespace moos::cfg {

inline constexpr const char *arch = MOOSK_CFG_ARCH;
inline constexpr bool debug = MOOSK_CFG_DEBUG;

/* sched */
inline constexpr unsigned sched_tick_hz = MOOSK_CFG_SCHED_TICK_HZ;
inline constexpr unsigned sched_tick_ms = 1000 / sched_tick_hz;

/* drivers */
inline constexpr bool drivers_virtio = MOOSK_CFG_DRIVERS_VIRTIO;
inline constexpr bool drivers_p9 = MOOSK_CFG_DRIVERS_P9;
inline constexpr bool drivers_uart = MOOSK_CFG_DRIVERS_UART;

}  // namespace moos::cfg

namespace moos {

/* ---- runtime-tunable registry (kernel/config.cc) ----
 *
 * Entries reference live kernel variables ("sec.name" naming); set/get
 * take the full dotted name and parse/validate against the entry's type
 * and range. Returns 0 or -MOOSK_ENOENT/-MOOSK_EINVAL/-MOOSK_ERANGE.
 */
struct rt_entry {
  const char *sec;
  const char *name;
  const char *desc;
  int type; /* C_INT / C_BOOL / C_TEXT */
  void *ptr;
  long min, max;   /* C_INT range check */
  size_t text_cap; /* C_TEXT storage size */
};

enum { C_INT = 1, C_BOOL, C_TEXT };

const struct rt_entry *cfg_rt_first(void);
const struct rt_entry *cfg_rt_end(void);
int cfg_rt_set(const char *sec_dot_name, const char *value);
int cfg_rt_get(const char *sec_dot_name, char *out, size_t cap);

}  // namespace moos
