/* host-trapframe.cc — per-host-arch save/restore for host_trapframe.
 * Stage 1: aarch64 macOS implemented (the ucontext's arm thread state),
 * all other host arches stubbed. */
#if defined(__APPLE__) && defined(__aarch64__)
/* the SDK gates the deprecated ucontext types on _XOPEN_SOURCE, and the
 * macro must be set before the first libc header (we build -std=c++23,
 * i.e. __STRICT_ANSI__) */
#define _XOPEN_SOURCE 700
#endif

#include "host-trapframe.hh"

#if defined(__APPLE__) && defined(__aarch64__)

#include <ucontext.h>

/* aarch64 slot map: x0..x28 -> gpr[0..28], fp (x29) -> gpr[29],
 * lr (x30) -> gpr[30], gpr[31] stays 0 (xzr) */
#define HOST_TF_A64_FP 29
#define HOST_TF_A64_LR 30

void host_trapframe_save(struct host_trapframe *tf, const void *uc) {
  const ucontext_t *u = (const ucontext_t *)uc;
  const __darwin_arm_thread_state64 *ss = &u->uc_mcontext->__ss;
  for (unsigned i = 0; i < 29; i++)
    tf->gpr[i] = ss->__x[i];
  tf->gpr[HOST_TF_A64_FP] = ss->__fp;
  tf->gpr[HOST_TF_A64_LR] = ss->__lr;
  tf->gpr[31] = 0;
  tf->sp = ss->__sp;
  tf->pc = ss->__pc;
  tf->flags = ss->__cpsr;
}

void host_trapframe_restore(const struct host_trapframe *tf, void *uc) {
  ucontext_t *u = (ucontext_t *)uc;
  __darwin_arm_thread_state64 *ss = &u->uc_mcontext->__ss;
  for (unsigned i = 0; i < 29; i++)
    ss->__x[i] = tf->gpr[i];
  ss->__fp = tf->gpr[HOST_TF_A64_FP];
  ss->__lr = tf->gpr[HOST_TF_A64_LR];
  ss->__sp = tf->sp;
  ss->__pc = tf->pc;
  ss->__cpsr = (uint32_t)tf->flags;
}

#else

/* stubbed: only aarch64 macOS is implemented in stage 1 */
void host_trapframe_save(struct host_trapframe *tf, const void *uc) {
  (void)tf;
  (void)uc;
}
void host_trapframe_restore(const struct host_trapframe *tf, void *uc) {
  (void)tf;
  (void)uc;
}

#endif
