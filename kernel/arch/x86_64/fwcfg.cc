#include "hal_arch.hh"
/* fw_cfg DTB loader (x86): QEMU x86 machines have no -dtb, so the boot
 * dtb rides in as a fw_cfg file:
 *   -fw_cfg name=opt/moos-dtb,file=<...>/moos.dtb
 * Uses the legacy byte interface (selector port 0x510, data port 0x511;
 * the read offset persists per selector) — the dtb is a few hundred
 * bytes, no need for the DMA engine. Returns the address of a static
 * buffer holding the dtb (parses in place), or 0 if absent/too big. */
#include <stdint.h>

#include "fwcfg.hh"
#include "hal_arch.hh"
#include "moosk/string.hh"

#define FWCFG_PORT_SEL 0x510
#define FWCFG_PORT_DATA 0x511

#define FWCFG_FILE_DIR 0x0019

/* file-directory entry, all fields big-endian on the wire */
struct fwc_file {
  uint32_t size;
  uint16_t select;
  uint16_t reserved;
  char name[56];
} __attribute__((packed));

static uint8_t dtb_buf[65536] __attribute__((aligned(16)));

static void fwc_select(uint16_t sel) {
  moos::hal::hal_out16(FWCFG_PORT_SEL, sel);
}

static uint8_t fwc_read8(void) { return moos::hal::hal_in8(FWCFG_PORT_DATA); }

/* the four reads MUST be sequential (evaluation order of the operands
 * in one expression is unspecified — a | chain swaps the bytes) */
static uint32_t fwc_read32be(void) {
  uint32_t v = 0;
  v = (v << 8) | fwc_read8();
  v = (v << 8) | fwc_read8();
  v = (v << 8) | fwc_read8();
  v = (v << 8) | fwc_read8();
  return v;
}

uintptr_t x86_boot_dtb(void) {
  fwc_select(FWCFG_FILE_DIR);
  uint32_t count = fwc_read32be();
  if (count > 64)
    count = 64;

  for (uint32_t i = 0; i < count; i++) {
    struct fwc_file f;
    f.size = fwc_read32be();
    f.select = (uint16_t)(fwc_read8() << 8); /* big-endian, sequential */
    f.select |= fwc_read8();
    (void)fwc_read8(); /* reserved */
    (void)fwc_read8();
    for (unsigned j = 0; j < sizeof(f.name); j++)
      f.name[j] = (char)fwc_read8();

    if (f.size == 0 || f.size > sizeof(dtb_buf))
      continue;
    if (memcmp(f.name, "opt/moos-dtb", 12) != 0)
      continue;

    fwc_select(f.select);
    for (uint32_t b = 0; b < f.size; b++)
      dtb_buf[b] = fwc_read8();
    return (uintptr_t)dtb_buf;
  }
  return 0;
}
