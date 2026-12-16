/* moosk c-shim: sys/time.h */
#ifndef MOOSK_CMOOSK_CSHIM_SYS_TIME_H
#define MOOSK_CMOOSK_CSHIM_SYS_TIME_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
#include <time.h>
struct timeval {
  time_t tv_sec;
  long tv_usec;
};
struct timezone {
  int tz_minuteswest;
  int tz_dsttime;
};
int gettimeofday(struct timeval *tv, struct timezone *tz);
#ifdef __cplusplus
}
#endif
#endif
