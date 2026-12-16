/* bochs-display PCI driver for aarch64 virt: scan PCIe ECAM for 1234:1111,
 * map BAR0 (vram) + BAR2 (VBE regs), set 640x480x32 LFB mode.
 * aarch64-only: the ECAM region is only MMU-mapped there (an rv64 probe
 * would load-fault at ECAM_BASE; x86 has gpu=False in the dhall config). */
#include <stdint.h>

#include "bochs-display.hh"
#include "hal.hh"
#include "printk.hh"

namespace moos {
namespace hal {
namespace bochs_display {

#if defined(__aarch64__)

/* aarch64 virt PCIe ECAM base (from QEMU virt machine) */
#define ECAM_BASE 0x4010000000UL
#define PCI_ECAM_BUS_SHIFT 20
#define PCI_ECAM_DEV_SHIFT 15
#define PCI_ECAM_FN_SHIFT 12

#define PCI_VENDOR_BOCHS 0x1234
#define PCI_DEVICE_BOCHS 0x1111

#define PCI_CMD 0x04 /* bit 1 = memory space enable */
#define PCI_BAR0 0x10
#define PCI_BAR2 0x18
#define PCI_BUS0_DEV_MAX 32     /* bus 0: dev 0..31, fn 0 */
#define PCI_NO_DEVICE 0xffff    /* vendor-id read on an absent slot */
#define PCI_BAR_ADDR_MASK 0xFUL /* low BAR bits are flags, not address */

/* our own BAR assignment: 32-bit MMIO windows inside the low 1 GiB device
 * block (already MMU-mapped) — BAR0 = 16 MiB vram, BAR2 = 4 KiB registers */
#define BOCHS_VRAM_WINDOW 0x10000000UL
#define BOCHS_REGS_WINDOW 0x11000000UL

/* VBE register indices (bochs-vbe.h) */
#define VBE_ID 0x0
#define VBE_XRES 0x1
#define VBE_YRES 0x2
#define VBE_BPP 0x3
#define VBE_ENABLE 0x4
#define VBE_ENABLED 0x01
#define VBE_LFB 0x40

#define BOCHS_REGS_OFF 0x500 /* VBE index/data ports in BAR2 */

#define FB_W 640
#define FB_H 480
#define FB_BPP 32

static uintptr_t regs; /* BAR2 base (VBE ports) */
static struct fb fb;
static bool ready;

static uint32_t ecam_read32(uint8_t bus, uint8_t dev, uint8_t fn, uint8_t off) {
  return hal_read32(ECAM_BASE + ((uint32_t)bus << PCI_ECAM_BUS_SHIFT) +
                    ((uint32_t)dev << PCI_ECAM_DEV_SHIFT) +
                    ((uint32_t)fn << PCI_ECAM_FN_SHIFT) + off);
}
static uint16_t ecam_read16(uint8_t bus, uint8_t dev, uint8_t fn, uint8_t off) {
  return hal_read16(ECAM_BASE + ((uint32_t)bus << PCI_ECAM_BUS_SHIFT) +
                    ((uint32_t)dev << PCI_ECAM_DEV_SHIFT) +
                    ((uint32_t)fn << PCI_ECAM_FN_SHIFT) + off);
}
static void ecam_write16(uint8_t bus, uint8_t dev, uint8_t fn, uint8_t off,
                         uint16_t v) {
  hal_write16(ECAM_BASE + ((uint32_t)bus << PCI_ECAM_BUS_SHIFT) +
                  ((uint32_t)dev << PCI_ECAM_DEV_SHIFT) +
                  ((uint32_t)fn << PCI_ECAM_FN_SHIFT) + off,
              v);
}
/* ecam_write32 kept for future 64-bit BAR writes; silence -Wunused for now */
[[maybe_unused]] static void ecam_write32(uint8_t bus, uint8_t dev, uint8_t fn,
                                          uint8_t off, uint32_t v) {
  hal_write32(ECAM_BASE + ((uint32_t)bus << PCI_ECAM_BUS_SHIFT) +
                  ((uint32_t)dev << PCI_ECAM_DEV_SHIFT) +
                  ((uint32_t)fn << PCI_ECAM_FN_SHIFT) + off,
              v);
}

static void vbe_write16(uint16_t index, uint16_t val) {
  /* VBE regs are at BAR2+0x500+(index*2): QEMU uses addr>>1 as index */
  hal_write16(regs + BOCHS_REGS_OFF + index * 2, val);
}
static uint16_t vbe_read16(uint16_t index) {
  return hal_read16(regs + BOCHS_REGS_OFF + index * 2);
}

int init(void) {
  if (ready)
    return 0;
  /* scan bus 0 for bochs-display (QEMU places it at dev 2, but scan all) */
  uint8_t bus = 0, dev = 0, fn = 0;
  bool found = false;
  for (dev = 0; dev < PCI_BUS0_DEV_MAX && !found; dev++) {
    uint32_t id = ecam_read32(bus, dev, 0, 0);
    if ((id & 0xffff) == PCI_NO_DEVICE)
      continue; /* no device */
    if ((id & 0xffff) == PCI_VENDOR_BOCHS && (id >> 16) == PCI_DEVICE_BOCHS) {
      found = true;
      break;
    }
  }
  if (!found)
    return -1;

  /* Assign BARs ourselves (no BIOS on aarch64); write BARs BEFORE
   * enabling memory decode. */
  uintptr_t vram = BOCHS_VRAM_WINDOW;
  uintptr_t bar2 = BOCHS_REGS_WINDOW;
  /* BAR0 is 64-bit prefetchable: set flag bits 2 (64-bit) and 3 (prefetch) */
  ecam_write32(bus, dev, fn, PCI_BAR0, (uint32_t)vram | 0x4 | 0x8);
  ecam_write32(bus, dev, fn, PCI_BAR0 + 4, 0);
  ecam_write32(bus, dev, fn, PCI_BAR2, (uint32_t)bar2);
  /* enable memory space access */
  uint16_t cmd = ecam_read16(bus, dev, fn, PCI_CMD);
  ecam_write16(bus, dev, fn, PCI_CMD, cmd | 0x02);
  /* re-read to confirm */
  uint32_t bar0_lo = ecam_read32(bus, dev, fn, PCI_BAR0);
  uint32_t bar0_hi = ecam_read32(bus, dev, fn, PCI_BAR0 + 4);
  vram = (uintptr_t)bar0_lo | ((uintptr_t)bar0_hi << 32);
  vram &= ~PCI_BAR_ADDR_MASK;
  uint32_t bar2_lo = ecam_read32(bus, dev, fn, PCI_BAR2);
  regs = (uintptr_t)(bar2_lo & ~PCI_BAR_ADDR_MASK);

  /* verify VBE ID */
  if (vbe_read16(VBE_ID) < 0xB0C0)
    return -1;

  /* set 640x480x32 LFB mode */
  vbe_write16(VBE_XRES, FB_W);
  vbe_write16(VBE_YRES, FB_H);
  vbe_write16(VBE_BPP, FB_BPP);
  vbe_write16(VBE_ENABLE, VBE_ENABLED | VBE_LFB);

  fb.base = (uint8_t *)vram;
  fb.width = FB_W;
  fb.height = FB_H;
  fb.stride = FB_W * 4;
  ready = true;
  pr_info("bochs-display: %ux%u fb at 0x%lx\n", fb.width, fb.height,
          (unsigned long)fb.base);
  return 0;
}

bool available(void) { return ready; }

int get_fb(struct fb *out) {
  if (!ready)
    return -1;
  *out = fb;
  return 0;
}
#else  /* !__aarch64__: no ECAM mapping, never probe */
bool available(void) { return false; }
int get_fb(struct fb *) { return -1; }
int init(void) { return -1; }
#endif /* __aarch64__ */

} /* namespace bochs_display */
} /* namespace hal */
} /* namespace moos */
