/* M-mode trap frame — layout must match trap.S. regs[n] = x(n+1). */
#ifndef RV64_TRAPFRAME_H
#define RV64_TRAPFRAME_H

struct trapframe {
  unsigned long regs[31];
};

void trap_entry(void);

#endif /* RV64_TRAPFRAME_H */
