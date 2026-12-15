/* moosk sshd shim: time.h (UTC-only, moosk uptime based) */
#ifndef SHIM_TIME_H
#define SHIM_TIME_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
struct tm {
  int tm_sec, tm_min, tm_hour, tm_mday, tm_mon, tm_year, tm_wday, tm_yday,
      tm_isdst;
};
time_t time(time_t *t);
struct tm *gmtime(const time_t *t);
struct tm *localtime(const time_t *t);
clock_t clock(void);
int nanosleep(const struct timespec *req, struct timespec *rem);
size_t strftime(char *s, size_t max, const char *format, const struct tm *tm);
#ifdef __cplusplus
}
#endif
#endif
