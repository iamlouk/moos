// config.cc — runtime-tunable kernel config registry.
//
// Subsystems expose tunables by adding rows to cfg_rt_table[] (the
// pointers must reference live kernel variables). The `config` shell
// command and the MOOSK_SYS_CONFIG_GET/SET syscalls sit on top of this
// table; static (compile-time) values stay in config.hh / config.def.
#include "config.hh"
#include "moosk/moosk.hh"
#include "moosk/printf.hh"
#include "util.hh"

namespace moos {
extern long sched_tick_ms; /* defined in sched.cc */
}

namespace moos::cfg {

/* owned by sched.cc, tuned via the registry */


static const struct rt_entry rt_table[] = {
    {"sched", "tick_ms", "scheduler tick interval (ms)", C_INT,
     &(::moos::sched_tick_ms), 1, 100, 0},
};
static const struct rt_entry *const rt_table_end =
    &rt_table[sizeof(rt_table) / sizeof(rt_table[0])];

const struct rt_entry *rt_first(void) { return rt_table; }
const struct rt_entry *rt_end(void) { return rt_table_end; }

/* "sec.name" -> entry, NULL if unknown (name section must match exactly,
 * the name part exactly too — no prefix matching) */
static const struct rt_entry *rt_lookup(const char *sec_dot_name) {
  const char *dot = strchr(sec_dot_name, '.');
  size_t sec_len = dot ? (size_t)(dot - sec_dot_name) : strlen(sec_dot_name);
  for (const struct rt_entry *e = rt_table; e < rt_table_end; e++) {
    if (strncmp(e->sec, sec_dot_name, sec_len) || e->sec[sec_len])
      continue;
    if (strcmp(e->name, dot ? dot + 1 : ""))
      continue;
    return e;
  }
  return NULL;
}

int rt_set(const char *sec_dot_name, const char *value) {
  const struct rt_entry *e = rt_lookup(sec_dot_name);
  if (!e)
    return MOOSK_ENOENT;

  switch (e->type) {
  case C_INT: {
    /* u32_parse does the digit loop WITH overflow check (the old
     * hand-rolled one wrapped silently on huge input) */
    int neg = 0;
    if (*value == '-') {
      neg = 1;
      value++;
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
    if (!strcmp(value, "1") || !strcmp(value, "on") || !strcmp(value, "true")) {
      *(bool *)e->ptr = true;
      return 0;
    }
    if (!strcmp(value, "0") || !strcmp(value, "off") ||
        !strcmp(value, "false")) {
      *(bool *)e->ptr = false;
      return 0;
    }
    return MOOSK_EINVAL;
  case C_TEXT: {
    size_t n = strlen(value);
    if (n >= e->text_cap)
      return MOOSK_ERANGE;
    memcpy(e->ptr, value, n + 1);
    return 0;
  }
  }
  return MOOSK_EINVAL;
}

int rt_get(const char *sec_dot_name, char *out, size_t cap) {
  const struct rt_entry *e = rt_lookup(sec_dot_name);
  if (!e)
    return MOOSK_ENOENT;
  switch (e->type) {
  case C_INT:
    moosk_snprintf(out, cap, "%ld", *(long *)e->ptr);
    break;
  case C_BOOL:
    moosk_snprintf(out, cap, "%d", *(bool *)e->ptr ? 1 : 0);
    break;
  case C_TEXT:
    moosk_snprintf(out, cap, "%s", (const char *)e->ptr);
    break;
  }
  return 0;
}

}  // namespace moos::cfg
