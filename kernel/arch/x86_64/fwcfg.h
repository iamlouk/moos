/* fw_cfg DTB loader (x86 only). */
#ifndef X86_FWCFG_H
#define X86_FWCFG_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

uintptr_t x86_boot_dtb(void);

#ifdef __cplusplus
}
#endif

#endif /* X86_FWCFG_H */
