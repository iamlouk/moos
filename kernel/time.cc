#include <stdint.h>

#include "mach.h"
#include "time.h"
namespace moos {
using namespace moos::hal;

static uint64_t boot_ticks;

void time_init(void) { boot_ticks = mach_timer_now(); }

uint64_t time_uptime_ms(void) {
  return (mach_timer_now() - boot_ticks) * 1000 / mach_timer_freq();
}
} /* namespace moos */
