/* S-mode trap frame — layout must match trap_entry.S.
 * regs[n] = x(n+1) (regs[1] = sp); [248] sepc, [256] sstatus,
 * [264..520] f0..f31, [520] fcsr. */
#ifndef RV64_TRAPFRAME_H
#define RV64_TRAPFRAME_H

#define TRAPFRAME_SIZE 528

struct trapframe {
  unsigned long regs[31]; /* x1..x31 */
  unsigned long sepc;     /* offset 248 */
  unsigned long sstatus;  /* offset 256 */
  unsigned long fp[32];   /* f0..f31, offsets 264..512 */
  unsigned long fcsr;     /* offset 520 */
};

static_assert(sizeof(struct trapframe) == TRAPFRAME_SIZE,
              "trapframe layout drifted from trap_entry.S / TRAPFRAME_SIZE");

extern "C" {
void trap_entry(void);
}

#endif /* RV64_TRAPFRAME_H */
