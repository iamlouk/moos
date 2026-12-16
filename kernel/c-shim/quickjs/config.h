/* kernel/c-shim/quickjs/config.h — per-dep config for the QuickJS leg of the
 * shared C shim (consumed by kernel/c-shim/*.cc via -I kernel/c-shim/quickjs,
 * not by the vendored quickjs sources themselves). */
#ifndef MOOSK_CSHIM_QUICKJS_CONFIG_H
#define MOOSK_CSHIM_QUICKJS_CONFIG_H

/* this leg owns the strong symbol set; the sshd leg's duplicates are weak */
#define CSHIM_DEP_QUICKJS 1
#define CSHIM_SYM
/* moosk has no RTC: boot is the epoch (JS Date starts at 1970 + uptime) */
#define CSHIM_TIME_EPOCH 0

#endif
