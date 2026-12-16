// Runtime-tunable config registry: cfg_rt_table[] rows back the `config`
// shell command and MOOSK_SYS_CONFIG_GET/SET; static values live in
// config.hh / config.def.
#include "config.hh"
#include "moosk/moosk.hh"
#include "moosk/printf.hh"
#include "util.hh"

namespace moos {
extern long sched_tick_ms; /* defined in sched.cc */
extern long sched_stall_ms;
namespace net {
#if MOOSK_CFG_DRIVERS_NET
extern long tcp_wait_ms; /* defined in net.cc */
extern long tcp_timeout_ms;
extern long tcp_keepalive_ms;
extern long arp_ms;
extern long ping_ms;
extern long udp_ms;
extern long engine_max_wait_ms;
extern long engine_idle_wait_ms;
#endif
} // namespace net
} // namespace moos

namespace moos::cfg {

/*
 * Runtime knobs: values are ordinary kernel variables owned by the
 * subsystem that reads them; the min/max columns keep a CONFIG_SET from
 * wedging the kernel (a 0 ms tick would spin, a 0 ms wait would busy-poll).
 */

static const struct rt_entry rt_table[] = {
    {"sched", "tick_ms", "scheduler tick interval (ms)", C_INT,
     &(::moos::sched_tick_ms), 1, 100, 0},
    {"sched", "stall_ms",
     "stall watchdog threshold (ms, debug builds: 0 disables the dump)", C_INT,
     &(::moos::sched_stall_ms), 0, 600000, 0},
#if MOOSK_CFG_DRIVERS_NET
    {"net", "tcp_wait_ms", "tcp connect/send/recv wait budget (ms)", C_INT,
     &(::moos::net::tcp_wait_ms), 10, 600000, 0},
    {"net", "tcp_timeout_ms",
     "tcp connect/retransmit give-up timeout (ms, 0 = never)", C_INT,
     &(::moos::net::tcp_timeout_ms), 0, 600000, 0},
    {"net", "tcp_keepalive_ms", "tcp keep-alive interval (ms, 0 = off)", C_INT,
     &(::moos::net::tcp_keepalive_ms), 0, 3600000, 0},
    {"net", "arp_ms", "arp resolution wait budget (ms)", C_INT,
     &(::moos::net::arp_ms), 10, 60000, 0},
    {"net", "ping_ms", "ping reply wait budget (ms)", C_INT,
     &(::moos::net::ping_ms), 10, 60000, 0},
    {"net", "udp_ms", "udp reply wait budget (ms)", C_INT,
     &(::moos::net::udp_ms), 10, 60000, 0},
    {"net", "engine_max_wait_ms", "cap on one net-task engine wait (ms)", C_INT,
     &(::moos::net::engine_max_wait_ms), 1, 60000, 0},
    {"net", "engine_idle_wait_ms", "net-task wait without engine timers (ms)",
     C_INT, &(::moos::net::engine_idle_wait_ms), 10, 3600000, 0},
#endif
};
static const struct rt_entry *const rt_table_end =
    &rt_table[sizeof(rt_table) / sizeof(rt_table[0])];

const struct rt_entry *rt_first(void) { return rt_table; }
const struct rt_entry *rt_end(void) { return rt_table_end; }

const moosk_cfg_static_ent *ct_first(void) { return moosk_cfg_static; }
const moosk_cfg_static_ent *ct_end(void) {
  return &moosk_cfg_static[sizeof(moosk_cfg_static) /
                           sizeof(moosk_cfg_static[0])];
}

/* "sec.name" -> static (compile-time) knob, NULL if unknown */
static const moosk_cfg_static_ent *ct_lookup(moosk::strref sec_dot_name) {
  unsigned dot = sec_dot_name.find('.');
  moosk::strref sec = sec_dot_name.slice(0, dot);
  moosk::strref name =
      dot < sec_dot_name.size() ? sec_dot_name.slice(dot + 1) : moosk::strref();
  for (const moosk_cfg_static_ent *e = ct_first(); e < ct_end(); e++) {
    if (e->sec != sec)
      continue;
    if (e->name != name)
      continue;
    return e;
  }
  return NULL;
}

/* "sec.name" -> entry, NULL if unknown (name section must match exactly,
 * the name part exactly too — no prefix matching) */
static const struct rt_entry *rt_lookup(moosk::strref sec_dot_name) {
  unsigned dot = sec_dot_name.find('.');
  moosk::strref sec = sec_dot_name.slice(0, dot);
  moosk::strref name =
      dot < sec_dot_name.size() ? sec_dot_name.slice(dot + 1) : moosk::strref();
  for (const struct rt_entry *e = rt_table; e < rt_table_end; e++) {
    if (e->sec != sec)
      continue;
    if (e->name != name)
      continue;
    return e;
  }
  return NULL;
}

int rt_set(moosk::strref sec_dot_name, moosk::strref value) {
  const struct rt_entry *e = rt_lookup(sec_dot_name);
  if (!e)
    return ct_lookup(sec_dot_name) ? MOOSK_EPERM : MOOSK_ENOENT;

  switch (e->type) {
  case C_INT: {
    /* u32_parse does the digit loop WITH overflow check (the old
     * hand-rolled one wrapped silently on huge input) */
    int neg = 0;
    if (!value.empty() && value[0] == '-') {
      neg = 1;
      value = value.slice(1);
    }
    uint32_t mag;
    if (u32_parse(value, &mag))
      return MOOSK_EINVAL;
    long v = neg ? -(long)mag : (long)mag;
    if (v < e->min || v > e->max)
      return MOOSK_ERANGE;
    *(long *)e->ptr = v;
    return 0;
  }
  case C_BOOL:
    if (value == "1" || value == "on" || value == "true") {
      *(bool *)e->ptr = true;
      return 0;
    }
    if (value == "0" || value == "off" || value == "false") {
      *(bool *)e->ptr = false;
      return 0;
    }
    return MOOSK_EINVAL;
  case C_TEXT: {
    if (value.size() >= e->text_cap)
      return MOOSK_ERANGE;
    memcpy(e->ptr, value.data(), value.size());
    ((char *)e->ptr)[value.size()] = 0;
    return 0;
  }
  }
  return MOOSK_EINVAL;
}

long rt_read(const struct rt_entry *e, char *out, size_t cap) {
  switch (e->type) {
  case C_INT:
    return moosk_snprintf(out, cap, "%ld", *(long *)e->ptr);
  case C_BOOL:
    return moosk_snprintf(out, cap, "%d", *(bool *)e->ptr ? 1 : 0);
  case C_TEXT:
    return moosk_snprintf(out, cap, "%s", (const char *)e->ptr);
  }
  return MOOSK_EINVAL;
}

long rt_get(moosk::strref sec_dot_name, char *out, size_t cap) {
  const struct rt_entry *e = rt_lookup(sec_dot_name);
  if (e)
    return rt_read(e, out, cap);
  const moosk_cfg_static_ent *c = ct_lookup(sec_dot_name);
  return c ? moosk_snprintf(out, cap, "%v", c->value.arg()) : MOOSK_ENOENT;
}

} // namespace moos::cfg
