/* Trap frame — layout must match trap_entry.S.
 * [0..512) = XMM/SSE state (fxsave area, 16-byte aligned base),
 * [512..632) = gprs (saved COPIES for C; the live iretq frame (rip, cs,
 * rflags, [rsp, ss] pushed by the CPU) sits at the high end and iretq
 * consumes it directly: same-privilege iretq pops 3 words, user-origin
 * pops 5). */
#ifndef X86_TRAPFRAME_H
#define X86_TRAPFRAME_H

#define TRAPFRAME_SIZE 688

struct trapframe {
  unsigned char xmm[512]; /* offset 0, fxsave/fxrstor area (XMM0-15 + hdr) */
  /* gprs are saved COPIES for C: [0]=rax [1]=rbx [2]=rcx [3]=rdx
   * [4]=rdi [5]=rsi [6]=rbp [7]=r8 ... [14]=r15 (push order in
   * trap_entry.S), offsets 512..632 */
  unsigned long gprs[15];
  unsigned long rip;      /* copy, offset 632 */
  unsigned long cs;       /* copy, offset 640 */
  unsigned long rflags;   /* copy, offset 648 */
  unsigned long rsp;      /* copy (interrupted rsp), offset 656 */
  unsigned long ss;       /* copy (0 for kernel-origin), offset 664 */
  unsigned long vector;   /* offset 672 */
  unsigned long errcode;  /* copy, offset 680 */
};

static_assert(sizeof(struct trapframe) == TRAPFRAME_SIZE,
              "trapframe layout drifted from trap_entry.S / TRAPFRAME_SIZE");

extern "C" {
void trap_entry(void);

}

#endif /* X86_TRAPFRAME_H */
