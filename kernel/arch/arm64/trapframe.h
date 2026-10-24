/* AArch64 trap frame — layout must match trap.S.
 * regs[0..30] = x0..x30, regs[31] = saved sp. */
#ifndef ARM64_TRAPFRAME_H
#define ARM64_TRAPFRAME_H

struct trapframe {
  unsigned long regs[32];
};

void trap_vectors(void);
void trap_sync_dispatch(struct trapframe *tf);
void trap_irq_dispatch(struct trapframe *tf);

#endif /* ARM64_TRAPFRAME_H */
