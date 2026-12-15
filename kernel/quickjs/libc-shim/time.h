#ifdef __cplusplus
extern "C" {
#endif
#pragma once
#include <stddef.h>
typedef long time_t;
struct timespec {
  long tv_sec, tv_nsec;
};
struct tm {
  int tm_sec, tm_min, tm_hour, tm_mday, tm_mon, tm_year, tm_wday, tm_yday,
      tm_isdst;
};
struct tm *localtime_r(const time_t *, struct tm *);
struct tm *gmtime_r(const time_t *, struct tm *);
time_t time(time_t *);
int clock_gettime(int, struct timespec *);
time_t mktime(struct tm *);
double difftime(time_t, time_t);
#ifdef __cplusplus
}
#endif
