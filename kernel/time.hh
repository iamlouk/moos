/* Time: uptime in ms via the arch timer. */
#ifndef TIME_H
#define TIME_H

#include <stdint.h>

#include "moosk/attrs.hh"
namespace moos {

void time_init(void);
/* plain counter read, never blocks */
uint64_t time_uptime_ms(void) MOOSK_NO_BLOCK;

} /* namespace moos */

#endif /* TIME_H */
