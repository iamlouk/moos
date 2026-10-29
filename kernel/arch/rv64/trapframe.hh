/* S-mode trap frame — layout must match trap_entry.S.
 * regs[n] = x(n+1) (regs[1] = sp); [248] sepc, [256] sstatus. */
#ifndef RV64_TRAPFRAME_H
#define RV64_TRAPFRAME_H

struct trapframe {
  unsigned long regs[31]; /* x1..x31 */
  unsigned long sepc;     /* offset 248 */
  unsigned long sstatus;  /* offset 256 */
};

extern "C" {
void trap_entry(void);
}

#endif /* RV64_TRAPFRAME_H */
