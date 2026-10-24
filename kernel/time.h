/* CLINT mtime based uptime. */
#ifndef TIME_H
#define TIME_H

#include <stdint.h>

void time_init(void);
uint64_t time_mtime(void);
uint64_t time_uptime_ms(void);

#endif /* TIME_H */
