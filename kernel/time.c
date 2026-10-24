#include <stdint.h>

#include "arch/rv64/hal.h"
#include "platform.h"
#include "time.h"

static uint64_t boot_mtime;

uint64_t time_mtime(void) { return hal_read64(platform_clint_base + 0xbff8); }

void time_init(void) { boot_mtime = time_mtime(); }

uint64_t time_uptime_ms(void) {
  return (time_mtime() - boot_mtime) * 1000 / platform_timebase_hz;
}
