/* guest-rt.cc — compiled INTO host-arch moosk guest ELFs (MOOSK_HOST_GUEST).
 * The guest runs in-process inside the moos-host runner, so its syscalls
 * are plain calls through this trampoline; the runner patches
 * moos_host_syscall_fn to its moos_host_syscall FFI entry right after
 * loading the guest ELF (the symbol address comes from the guest's symtab,
 * and user VAs are real host addresses in the hosted core). */
#include <stdint.h>

extern "C" void *moos_host_syscall_fn = nullptr;

extern "C" long moos_host_guest_syscall(long n, long a, long b, long c,
                                        long d) {
  using fn_t = long (*)(long, long, long, long, long);
  return ((fn_t)moos_host_syscall_fn)(n, a, b, c, d);
}
