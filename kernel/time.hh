/* Time: uptime in ms via the arch timer. */
#ifndef TIME_H
#define TIME_H

#include <stdint.h>

#include "moosk/attrs.hh"

#define MSEC_PER_SEC 1000L
#define NSEC_PER_SEC 1000000000L
#define NSEC_PER_MSEC 1000000L

namespace moos {

void time_init(void);
/* plain counter read, never blocks */
uint64_t time_uptime_ms(void) MOOSK_NO_BLOCK;

} /* namespace moos */

#endif /* TIME_H */
