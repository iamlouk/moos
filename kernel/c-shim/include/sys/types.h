/* moosk c-shim: sys/types.h */
#ifndef MOOSK_CSHIM_SYS_TYPES_H
#define MOOSK_CSHIM_SYS_TYPES_H
#ifdef __cplusplus
extern "C" {
#endif
#include <stddef.h>
#include <stdint.h>
typedef int pid_t;
typedef unsigned int uid_t;
typedef unsigned int gid_t;
typedef int mode_t;
typedef long ssize_t;
typedef long off_t;
typedef long time_t;
typedef long clock_t;
typedef unsigned int socklen_t;
typedef long suseconds_t;
typedef unsigned int u_int;
typedef unsigned char u_char;
typedef unsigned short u_short;
typedef unsigned long u_long;
struct timespec {
  time_t tv_sec;
  long tv_nsec;
};
typedef unsigned short sa_family_t;
#ifdef __cplusplus
}
#endif
#endif
