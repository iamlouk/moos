/* fw_cfg DTB loader (x86 only). */
#ifndef X86_FWCFG_H
#define X86_FWCFG_H

#include <stdint.h>

extern "C" {

uintptr_t x86_boot_dtb(void);

}

#endif /* X86_FWCFG_H */
