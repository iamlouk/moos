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

/* runtime knob defaults from the dhall `sched`/`net` records (the runtime
 * values live in sched.cc / net.cc and are the ones CONFIG_SET writes) */
inline constexpr unsigned sched_stall_ms = MOOSK_CFG_SCHED_STALL_MS;
inline constexpr unsigned net_tcp_wait_ms = MOOSK_CFG_NET_TCP_WAIT_MS;
inline constexpr unsigned net_tcp_timeout_ms = MOOSK_CFG_NET_TCP_TIMEOUT_MS;
inline constexpr unsigned net_tcp_keepalive_ms = MOOSK_CFG_NET_TCP_KEEPALIVE_MS;
inline constexpr unsigned net_arp_ms = MOOSK_CFG_NET_ARP_MS;
inline constexpr unsigned net_ping_ms = MOOSK_CFG_NET_PING_MS;
inline constexpr unsigned net_udp_ms = MOOSK_CFG_NET_UDP_MS;
inline constexpr unsigned net_engine_max_wait_ms =
    MOOSK_CFG_NET_ENGINE_MAX_WAIT_MS;
inline constexpr unsigned net_engine_idle_wait_ms =
    MOOSK_CFG_NET_ENGINE_IDLE_WAIT_MS;

/* limits: compile-time resource caps from the dhall `limits` groups
 * (grouped inventory of the formerly hard-coded kernel constants; docs
 * live in configs/schema.dhall). Also emitted as the moosk_cfg_static[]
 * table below, so every knob is visible via the `config` shell cmd /
 * CONFIG_GET (read-only there). */
inline constexpr unsigned fs_pipe_size = MOOSK_CFG_FS_PIPE_SIZE;
inline constexpr unsigned fs_p9_msize = MOOSK_CFG_FS_P9_MSIZE;
inline constexpr unsigned fs_p9_chunk = MOOSK_CFG_FS_P9_CHUNK;
inline constexpr unsigned fs_p9_last_fid = MOOSK_CFG_FS_P9_LAST_FID;
inline constexpr unsigned fs_max_mounts = MOOSK_CFG_FS_MAX_MOUNTS;
inline constexpr unsigned fs_max_fds = MOOSK_CFG_FS_MAX_FDS;
inline constexpr unsigned fs_sh_name_cap = MOOSK_CFG_FS_SH_NAME_CAP;
inline constexpr unsigned fs_sh_iobuf = MOOSK_CFG_FS_SH_IOBUF;
inline constexpr unsigned fs_rename_chunk = MOOSK_CFG_FS_RENAME_CHUNK;
inline constexpr unsigned sched_futex_buckets = MOOSK_CFG_SCHED_FUTEX_BUCKETS;
inline constexpr unsigned sched_task_stack_kib = MOOSK_CFG_SCHED_TASK_STACK_KIB;
inline constexpr unsigned sched_js_task_stack_kib =
    MOOSK_CFG_SCHED_JS_TASK_STACK_KIB;
inline constexpr unsigned sched_min_task_stack_kib =
    MOOSK_CFG_SCHED_MIN_TASK_STACK_KIB;
inline constexpr unsigned sched_snap_max = MOOSK_CFG_SCHED_SNAP_MAX;
inline constexpr unsigned sched_env_min_cap = MOOSK_CFG_SCHED_ENV_MIN_CAP;
inline constexpr unsigned elf_phdr_max = MOOSK_CFG_ELF_PHDR_MAX;
inline constexpr unsigned elf_rd_chunk = MOOSK_CFG_ELF_RD_CHUNK;
inline constexpr unsigned elf_ustack_pas_max = MOOSK_CFG_ELF_USTACK_PAS_MAX;
inline constexpr unsigned elf_lpage_max = MOOSK_CFG_ELF_LPAGE_MAX;
inline constexpr unsigned elf_argv_max = MOOSK_CFG_ELF_ARGV_MAX;
inline constexpr unsigned syscall_kpoll_max_ents =
    MOOSK_CFG_SYSCALL_KPOLL_MAX_ENTS;
inline constexpr unsigned syscall_ustack_pages = MOOSK_CFG_SYSCALL_USTACK_PAGES;
inline constexpr unsigned syscall_spawn_argv_max =
    MOOSK_CFG_SYSCALL_SPAWN_ARGV_MAX;
inline constexpr unsigned mm_arena_pages = MOOSK_CFG_MM_ARENA_PAGES;
inline constexpr unsigned mm_max_reserved = MOOSK_CFG_MM_MAX_RESERVED;
inline constexpr unsigned mm_heap_top_max = MOOSK_CFG_MM_HEAP_TOP_MAX;
inline constexpr unsigned dtb_max_nodes = MOOSK_CFG_DTB_MAX_NODES;
inline constexpr unsigned dtb_max_props = MOOSK_CFG_DTB_MAX_PROPS;
inline constexpr unsigned dtb_max_depth = MOOSK_CFG_DTB_MAX_DEPTH;
inline constexpr unsigned printk_defer_n = MOOSK_CFG_PRINTK_DEFER_N;
inline constexpr unsigned printk_defer_len = MOOSK_CFG_PRINTK_DEFER_LEN;
inline constexpr unsigned wasm_max_args = MOOSK_CFG_WASM_MAX_ARGS;
inline constexpr unsigned wasm_max_arg_len = MOOSK_CFG_WASM_MAX_ARG_LEN;
inline constexpr unsigned wasm_max_file_fds = MOOSK_CFG_WASM_MAX_FILE_FDS;
inline constexpr unsigned wasm_max_socket_fds = MOOSK_CFG_WASM_MAX_SOCKET_FDS;
inline constexpr unsigned wasm_sock_wait_ms = MOOSK_CFG_WASM_SOCK_WAIT_MS;
inline constexpr unsigned shell_line_max = MOOSK_CFG_SHELL_LINE_MAX;
inline constexpr unsigned shell_max_args = MOOSK_CFG_SHELL_MAX_ARGS;
inline constexpr unsigned net_rx_bufs = MOOSK_CFG_NET_RX_BUFS;
inline constexpr unsigned net_tx_bufs = MOOSK_CFG_NET_TX_BUFS;
/* net.arp_cache has no C++ consumer: the Rust stack crate reads it (see
 * lib/net/cfg.rs), so only the MOOSK_CFG_ macro exists for it. */
inline constexpr unsigned net_tx_pending = MOOSK_CFG_NET_TX_PENDING;
inline constexpr unsigned net_lb_pending = MOOSK_CFG_NET_LB_PENDING;
inline constexpr unsigned net_recv_buf = MOOSK_CFG_NET_RECV_BUF;
inline constexpr unsigned con_rx_ring = MOOSK_CFG_CON_RX_RING;
inline constexpr unsigned con_buf_size = MOOSK_CFG_CON_BUF_SIZE;
inline constexpr unsigned con_uart_rx_ring = MOOSK_CFG_CON_UART_RX_RING;
inline constexpr unsigned con_nconsoles = MOOSK_CFG_CON_NCONSOLES;
inline constexpr unsigned rng_pool = MOOSK_CFG_RNG_POOL;
inline constexpr unsigned rng_bufs = MOOSK_CFG_RNG_BUFS;
inline constexpr unsigned rng_buf_size = MOOSK_CFG_RNG_BUF_SIZE;
inline constexpr unsigned virtio_irq_devs = MOOSK_CFG_VIRTIO_IRQ_DEVS;
inline constexpr unsigned virtio_blk_queue = MOOSK_CFG_VIRTIO_BLK_QUEUE;
inline constexpr unsigned virtio_gpu_queue = MOOSK_CFG_VIRTIO_GPU_QUEUE;
inline constexpr unsigned virtio_kbd_events = MOOSK_CFG_VIRTIO_KBD_EVENTS;
inline constexpr unsigned virtio_kbd_keymap = MOOSK_CFG_VIRTIO_KBD_KEYMAP;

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
/* same for a known entry (the `config` listing) */
long rt_read(const struct rt_entry *e, char *out, size_t cap);

/* static (compile-time) knobs from the dhall `limits` groups, emitted by
 * config.def as moosk_cfg_static[] ({ sec, name, value }); rt_get reads
 * them, rt_set on them returns -MOOSK_EPERM (they are build-time only) */
const moosk_cfg_static_ent *ct_first(void);
const moosk_cfg_static_ent *ct_end(void);

} // namespace moos::cfg
