/* moosk syscall interface — arch-independent guest app API.
 *
 * write(fd, buf, len) returns len on success, negative error code on
 * failure. exit() never returns. All errors are return codes; there is
 * no errno-style global state in moos.
 */
#ifndef MOOSK_SYSCALL_H
#define MOOSK_SYSCALL_H

#include <stddef.h>
#include <stdint.h>

/* syscall numbers, shared across all moos arches */
#define MOOSK_SYS_WRITE 1
#define MOOSK_SYS_EXIT 2

#ifdef __cplusplus
extern "C" {
#endif

#if defined(__riscv)
static inline long moosk_syscall3(long n, long a, long b, long c) {
  register long a0 __asm__("a0") = a;
  register long a1 __asm__("a1") = b;
  register long a2 __asm__("a2") = c;
  register long a7 __asm__("a7") = n;
  __asm__ volatile("ecall"
                   : "+r"(a0)
                   : "r"(a1), "r"(a2), "r"(a7)
                   : "memory");
  return a0;
}
#elif defined(__aarch64__)
static inline long moosk_syscall3(long n, long a, long b, long c) {
  register long x0 __asm__("x0") = a;
  register long x1 __asm__("x1") = b;
  register long x2 __asm__("x2") = c;
  register long x8 __asm__("x8") = n;
  __asm__ volatile("svc #0"
                   : "+r"(x0)
                   : "r"(x1), "r"(x2), "r"(x8)
                   : "memory", "cc");
  return x0;
}
#else
#error "moos: unsupported arch"
#endif

#ifdef __cplusplus
}
#endif

static inline long moosk_write(long fd, const void *buf, size_t len) {
  return moosk_syscall3(MOOSK_SYS_WRITE, fd, (long)(uintptr_t)buf, (long)len);
}

static inline void moosk_exit(void) {
  moosk_syscall3(MOOSK_SYS_EXIT, 0, 0, 0);
  __builtin_unreachable();
}

#endif /* MOOSK_SYSCALL_H */
