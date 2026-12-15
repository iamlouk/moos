#ifdef __cplusplus
extern "C" {
#endif
#pragma once
#include <time.h>
struct timeval {
  long tv_sec, tv_usec;
};
int gettimeofday(struct timeval *, void *);
#ifdef __cplusplus
}
#endif
