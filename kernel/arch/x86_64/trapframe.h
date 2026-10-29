/* Trap frame — layout must match trap_entry.S.
 * gprs are saved COPIES for C; the live iretq frame (rip, cs, rflags,
 * [rsp, ss] pushed by the CPU) sits at the high end and iretq consumes
 * it directly: same-privilege iretq pops 3 words, user-origin pops 5. */
#ifndef X86_TRAPFRAME_H
#define X86_TRAPFRAME_H

struct trapframe {
  /* [0]=rax [1]=rbx [2]=rcx [3]=rdx [4]=rdi [5]=rsi [6]=rbp
   * [7]=r8 ... [14]=r15 (push order in trap_entry.S) */
  unsigned long gprs[15]; /* offset 0 */
  unsigned long rip;      /* copy, offset 120 */
  unsigned long cs;       /* copy, offset 128 */
  unsigned long rflags;   /* copy, offset 136 */
  unsigned long rsp;      /* copy (interrupted rsp), offset 144 */
  unsigned long ss;       /* copy (0 for kernel-origin), offset 152 */
  unsigned long vector;   /* offset 160 */
  unsigned long errcode;  /* copy, offset 168 */
};

#ifdef __cplusplus
extern "C" {
#endif
void trap_entry(void);

#ifdef __cplusplus
}
#endif

#endif /* X86_TRAPFRAME_H */
