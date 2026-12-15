/* host-trapframe.hh — generic host-arch-neutral trapframe for the host
 * runner. In the reworked runner each emulated hart is a host pthread and a
 * timer signal lands in a signal handler, so the "trap frame" is the host
 * thread's register state captured in a signal ucontext. Stage 1 skeleton:
 * fixed register slots in plain C stdlib/stdint types with per-host-arch
 * save/restore (aarch64 macOS via ucontext now, other hosts stubbed).
 * Nothing schedules through it yet — pthread-per-hart lands in stage 2. */
#ifndef HOST_TRAPFRAME_HH
#define HOST_TRAPFRAME_HH

#include <stdint.h>

/* generic register file: 32 GP slots. aarch64 maps x0..x28, fp, lr into
 * gpr[0..30] (gpr[31] stays 0 = xzr); x86_64's 16 GPRs fit with room to
 * spare. sp/pc/flags carry stack pointer, program counter and condition
 * flags (aarch64 pstate / x86_64 eflags). */
#define HOST_TF_GPR_COUNT 32

struct host_trapframe {
  uint64_t gpr[HOST_TF_GPR_COUNT];
  uint64_t sp;
  uint64_t pc;
  uint64_t flags;
};

/* capture the host thread's register state from a signal ucontext into tf
 * (save) / write it back (restore); uc is a ucontext_t * on POSIX hosts */
void host_trapframe_save(struct host_trapframe *tf, const void *uc);
void host_trapframe_restore(const struct host_trapframe *tf, void *uc);

#endif /* HOST_TRAPFRAME_HH */
