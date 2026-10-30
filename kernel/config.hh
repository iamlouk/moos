// config.hh — kernel view of the dhall target config.
// The MOOSK_CFG_* macros come from the generated config.def
// (build/<CONFIG>/config.def, rendered by `dhall text` from configs/*.dhall).
#pragma once

#include "config.def"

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
