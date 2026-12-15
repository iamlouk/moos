/* kernel/sshd/shim/config.h — the autoconf config.h dropbear expects, as a
 * fixed shim for moosk: entropy via our getrandom() shim (virtio-rng backed),
 * no fork/pty/utmp/shadow facilities. */
#ifndef MOOSK_SSHD_SHIM_CONFIG_H
#define MOOSK_SSHD_SHIM_CONFIG_H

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

#endif
