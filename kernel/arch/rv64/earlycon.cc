/* SBI legacy console: ecall CONSOLE_PUTCHAR(0x01), a0 = char.
 * Legacy ecalls clobber a1-a5 — declare it or the compiler keeps live
 * values there across the call. OpenSBI's M-mode handler also clobbers
 * tp and resets sscratch (both hold &cpus[cpu]), so save/restore them. */
#include <stdint.h>

#include "hal_arch.hh"
#include "moosk.hh"

namespace moos {
void arch_earlycon_puts(moosk::strref s) {
  for (unsigned i = 0; i < s.size(); i++) {
    unsigned long tp_save, ss_save;
    __asm__ volatile("mv %0, tp" : "=r"(tp_save));
    __asm__ volatile("csrr %0, sscratch" : "=r"(ss_save));
    register unsigned long a0 __asm__("a0") = (unsigned char)s[i];
    register unsigned long a6 __asm__("a6") = 0;
    register unsigned long a7 __asm__("a7") = 0x01;
    /* irqs off: OpenSBI leaves tp/sscratch clobbered until the restore */
    const unsigned long ie = hal::hal_irq_save();
    __asm__ volatile("ecall"
                     : "+r"(a0), "+r"(a6), "+r"(a7)
                     :
                     : "memory", "a1", "a2", "a3", "a4", "a5", "t0", "t1", "t2",
                       "t3", "t4", "t5", "t6");
    __asm__ volatile("mv tp, %0\n\tcsrw sscratch, %1"
                     :
                     : "r"(tp_save), "r"(ss_save)
                     : "memory");
    hal::hal_irq_restore(ie);
  }
}

} /* namespace moos */
