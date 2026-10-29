#include <stdint.h>

#include "mach.h"
#include "time.h"
namespace moos {

static uint64_t boot_ticks;

void time_init(void) { boot_ticks = hal::timer_now(); }

uint64_t time_uptime_ms(void) {
  return (hal::timer_now() - boot_ticks) * 1000 / hal::timer_freq();
}
} /* namespace moos */
