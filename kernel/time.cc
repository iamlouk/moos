#include <stdint.h>

#include "hal.hh"
#include "time.hh"
namespace moos {

static uint64_t boot_ticks;

void time_init(void) { boot_ticks = hal::timer_now(); }

uint64_t time_uptime_ms(void) {
  return (hal::timer_now() - boot_ticks) * MSEC_PER_SEC / hal::timer_freq();
}
} /* namespace moos */
