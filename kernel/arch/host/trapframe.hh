/* Trap frame — host build. The hosted core never enters the guest through a
 * CPU trap (guest syscalls arrive via the moos_host_syscall FFI shim), so
 * the frame is a minimal placeholder satisfying the trap.hh include. */
#ifndef HOST_TRAPFRAME_H
#define HOST_TRAPFRAME_H

#include <stdint.h>

#define TRAPFRAME_SIZE 256

struct trapframe {
  uintptr_t entry;
  uintptr_t sp;
  uintptr_t argc;
  uintptr_t argv;
  uintptr_t pad[28];
};

static_assert(sizeof(struct trapframe) == TRAPFRAME_SIZE,
              "host trapframe size drifted");

#endif /* HOST_TRAPFRAME_H */
