/* Global C++ operator new/delete, routed to the buddy allocator.
 * Freestanding (-fno-exceptions): OOM returns NULL, and the compiler
 * is told these never return via the sized/unsized split below. */
#include "moosk/alloc.hh"
#include <stddef.h>

/* std::align_val_t equivalent (no C++ stdlib available): must live in
 * namespace std with the same underlying type so compiler-emitted
 * aligned-new calls mangle to this symbol. */
namespace std {
enum class align_val_t : size_t;
}

/* plain new/delete (non-sized, non-aligned) */
void *operator new(size_t n) { return malloc(n); }
void *operator new[](size_t n) { return malloc(n); }
void operator delete(void *p) noexcept { free(p); }
void operator delete[](void *p) noexcept { free(p); }

/* sized delete: same allocator, size is ignored (buddy headers) */
void operator delete(void *p, size_t) noexcept { free(p); }
void operator delete[](void *p, size_t) noexcept { free(p); }

/* aligned new: buddy blocks are naturally aligned; round the order up
 * via moosk_alloc_aligned for over-aligned types */
void *operator new(size_t n, std::align_val_t a) {
  return moosk_alloc_aligned(n, (size_t)a);
}
void *operator new[](size_t n, std::align_val_t a) {
  return moosk_alloc_aligned(n, (size_t)a);
}
void operator delete(void *p, std::align_val_t) noexcept { free(p); }
void operator delete[](void *p, std::align_val_t) noexcept { free(p); }
void operator delete(void *p, size_t, std::align_val_t) noexcept { free(p); }
void operator delete[](void *p, size_t, std::align_val_t) noexcept { free(p); }

/* weak default for the container OOM hook (moosk.hh): outside the kernel
 * there is nobody to report a failed grow to, so trap. The kernel overrides
 * this with a panic that names the size (kernel/util.cc). */
__attribute__((weak, noreturn)) void moosk_oom_violation(unsigned long) {
  __builtin_trap();
}
