/* kernel/c-shim/sshd/config.h — per-dep config for the dropbear (sshd) leg of
 * the shared C shim: the autoconf config.h dropbear expects (entropy via our
 * getrandom() shim, virtio-rng backed; no fork/pty/utmp/shadow facilities)
 * plus the CSHIM_* knobs the shim impls are compiled with. */
#ifndef MOOSK_CSHIM_SSHD_CONFIG_H
#define MOOSK_CSHIM_SSHD_CONFIG_H

#define DROPBEAR_VERSION "2025.89-moosk"

#define HAVE_GETRANDOM 1
#define HAVE_CRYPT_H 1
#define HAVE_INTTYPES_H 1
#define HAVE_STDINT_H 1
#define HAVE_SYS_RANDOM_H 1
#define HAVE_NETINET_IN_H 1
#define HAVE_CRYPT 1
#define HAVE_STRUCT_SOCKADDR_STORAGE 1
#define HAVE_STRUCT_ADDRINFO 1
#define HAVE_STRUCT_IN6_ADDR 1
#define HAVE_STRUCT_SOCKADDR_IN6 1
#define AF_INET6 30

/* deliberately NOT defined (shim provides stubs): HAVE_FORK, HAVE_SHADOW_H,
 * HAVE_UTMP_H, HAVE_UTMPX_H, HAVE_LASTLOG_H, HAVE_PATHS_H, HAVE_NETINET_TCP_H,
 * HAVE_SYS_UIO_H, HAVE_ENDIAN_H, HAVE_LIBGEN_H, HAVE_SYS_PRCTL_H,
 * HAVE_NETINET_IN_SYSTM_H, HAVE_LIBUTIL_H, HAVE_UTIL_H */

#define DISABLE_ZLIB 1
#define HAVE_SYS_UIO_H 1
#define HAVE_NETINET_TCP_H 1

/* CSHIM_* knobs (consumed by kernel/c-shim/*.cc, not by dropbear itself): the
 * generic symbols this leg defines are weak — on rv64/arm64 the quickjs leg
 * owns the strong set and wins the link, exactly as before the merge; on
 * x86_64 (no quickjs leg) the weak ones are the only definitions. Wall clock
 * is 2026-01-01T00:00:00Z + uptime so dropbear log timestamps look sane. */
#define CSHIM_DEP_SSHD 1
#define CSHIM_SYM __attribute__((weak))
#define CSHIM_TIME_EPOCH 1767225600

#endif
