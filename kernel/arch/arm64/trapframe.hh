/* AArch64 trap frame — layout must match trap_entry.S.
 * regs[0..30] = x0..x30, regs[31] = saved sp ([248]): the USER sp
 * (SP_EL0) for a trap from EL0, the kernel sp for a trap from EL1;
 * [256] elr_el1, [264] spsr_el1, [272..784] q0..q31 (SIMD/FP),
 * [784] fpcr, [792] fpsr. */
#ifndef ARM64_TRAPFRAME_H
#define ARM64_TRAPFRAME_H

#define TRAPFRAME_SIZE 800

struct trapframe {
  unsigned long regs[32]; /* x0..x30, [31] = sp */
  unsigned long elr;      /* offset 256 */
  unsigned long spsr;     /* offset 264 */
  unsigned long fp[64];   /* q0..q31 as 16B each, offsets 272..784 */
  unsigned long fpcr;     /* offset 784 */
  unsigned long fpsr;     /* offset 792 */
};

static_assert(sizeof(struct trapframe) == TRAPFRAME_SIZE,
              "trapframe layout drifted from trap_entry.S / TRAPFRAME_SIZE");

extern "C" {

void trap_vectors(void);
void trap_sync_dispatch(struct trapframe *tf);
void trap_irq_dispatch(struct trapframe *tf);


}

#endif /* ARM64_TRAPFRAME_H */
