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
inline constexpr bool drivers_uart_host_console =
    MOOSK_CFG_DRIVERS_UART_HOST_CONSOLE;
inline constexpr bool drivers_hostfs = MOOSK_CFG_DRIVERS_HOSTFS;
inline constexpr bool drivers_virtio = MOOSK_CFG_DRIVERS_VIRTIO;
inline constexpr bool drivers_virtio_mmio = MOOSK_CFG_DRIVERS_VIRTIO_MMIO;
inline constexpr bool drivers_virtio_pci = MOOSK_CFG_DRIVERS_VIRTIO_PCI;
inline constexpr bool drivers_vserial = MOOSK_CFG_DRIVERS_VSERIAL;
inline constexpr bool drivers_p9 = MOOSK_CFG_DRIVERS_P9;

/* limits: compile-time resource caps from the dhall `limits` groups
 * (grouped inventory of the formerly hard-coded kernel constants; docs
 * live in configs/schema.dhall). Also emitted as the moosk_cfg_static[]
 * table below, so every knob is visible via the `config` shell cmd /
 * CONFIG_GET (read-only there). */
inline constexpr unsigned fs_pipe_size = MOOSK_CFG_FS_PIPE_SIZE;
inline constexpr unsigned fs_p9_msize = MOOSK_CFG_FS_P9_MSIZE;
inline constexpr unsigned fs_p9_chunk = MOOSK_CFG_FS_P9_CHUNK;
inline constexpr unsigned fs_max_mounts = MOOSK_CFG_FS_MAX_MOUNTS;
inline constexpr unsigned fs_max_fds = MOOSK_CFG_FS_MAX_FDS;
inline constexpr unsigned sched_futex_buckets = MOOSK_CFG_SCHED_FUTEX_BUCKETS;
inline constexpr unsigned sched_task_stack_kib = MOOSK_CFG_SCHED_TASK_STACK_KIB;
inline constexpr unsigned sched_js_task_stack_kib =
    MOOSK_CFG_SCHED_JS_TASK_STACK_KIB;
inline constexpr unsigned wasm_max_args = MOOSK_CFG_WASM_MAX_ARGS;
inline constexpr unsigned wasm_max_arg_len = MOOSK_CFG_WASM_MAX_ARG_LEN;
inline constexpr unsigned wasm_max_file_fds = MOOSK_CFG_WASM_MAX_FILE_FDS;
inline constexpr unsigned shell_line_max = MOOSK_CFG_SHELL_LINE_MAX;
inline constexpr unsigned shell_max_args = MOOSK_CFG_SHELL_MAX_ARGS;
inline constexpr unsigned net_rx_bufs = MOOSK_CFG_NET_RX_BUFS;
inline constexpr unsigned net_tx_bufs = MOOSK_CFG_NET_TX_BUFS;
inline constexpr unsigned net_arp_cache = MOOSK_CFG_NET_ARP_CACHE;
inline constexpr unsigned con_rx_ring = MOOSK_CFG_CON_RX_RING;
inline constexpr unsigned con_buf_size = MOOSK_CFG_CON_BUF_SIZE;
inline constexpr unsigned rng_pool = MOOSK_CFG_RNG_POOL;
inline constexpr unsigned rng_bufs = MOOSK_CFG_RNG_BUFS;

/*
 *
 * Entries reference live kernel variables ("sec.name" naming); set/get
 * take the full dotted name and parse/validate against the entry's type
 * and range. Returns 0 or -MOOSK_ENOENT/-MOOSK_EINVAL/-MOOSK_ERANGE
 * (-MOOSK_EPERM when the name is a compile-time knob, see ct_first()).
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

/* static (compile-time) knobs from the dhall `limits` groups, emitted by
 * config.def as moosk_cfg_static[] ({ sec, name, value }); rt_get reads
 * them, rt_set on them returns -MOOSK_EPERM (they are build-time only) */
const moosk_cfg_static_ent *ct_first(void);
const moosk_cfg_static_ent *ct_end(void);

} // namespace moos::cfg
