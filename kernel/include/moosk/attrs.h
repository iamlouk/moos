/* moosk static-analysis annotations.
 *
 * Clang-specific attributes, usable from both the kernel and the
 * userspace lib. They are no-ops on compilers without the attribute.
 *
 *  - MOOSK_NONNULL(...):  listed parameters must not be NULL (-Wnonnull)
 *  - MOOSK_RET_NONNULL:   result is never NULL
 *  - MOOSK_MALLOC:        returns ownership (analyzer: unix.Malloc)
 *  - MOOSK_TAKES(n):      callee takes ownership of parameter n
 *
 * BoundsSafety (-fbounds-safety, __counted_by/__sized_by) is adopted
 * per-struct as the kernel grows; the flag requires each annotated
 * member to carry the size relationship, so enable it once the first
 * counted_by fields land.
 *
 * Lock annotations: SMP will introduce real locks; until then the
 * kernel serializes with hal_irq_disable()/sched_wait() conventions
 * that clang's -Wthread-safety cannot see. MOOSK_GUARDED_BY(x) is
 * provided so lock-protected fields can be annotated from day one
 * (clang: __attribute__((guarded_by(x))), checked by -Wthread-safety).
 */
#ifndef MOOSK_ATTRS_H
#define MOOSK_ATTRS_H

#if defined(__has_attribute)
#if __has_attribute(null_retval) /* implies nonnull support */
#define MOOSK_NONNULL(...) __attribute__((nonnull(__VA_ARGS__)))
#define MOOSK_RET_NONNULL __attribute__((returns_nonnull))
#else
#define MOOSK_NONNULL(...)
#define MOOSK_RET_NONNULL
#endif
#if __has_attribute(ownership_returns)
#define MOOSK_MALLOC __attribute__((ownership_returns(malloc)))
#else
#define MOOSK_MALLOC
#endif
#if __has_attribute(ownership_takes)
#define MOOSK_TAKES(n) __attribute__((ownership_takes(malloc, n)))
#else
#define MOOSK_TAKES(n)
#endif
#if __has_attribute(guarded_by)
#define MOOSK_GUARDED_BY(x) __attribute__((guarded_by(x)))
#else
#define MOOSK_GUARDED_BY(x)
#endif
#if __has_attribute(counted_by)
/* enforceable with -fbounds-safety; homebrew clang 23.1.4 does not
 * accept the attribute yet, so annotate now and the checks turn on
 * when the toolchain does */
#define MOOSK_COUNTED_BY(p) __attribute__((counted_by(p)))
#else
#define MOOSK_COUNTED_BY(p)
#endif
#else
#define MOOSK_NONNULL(...)
#define MOOSK_RET_NONNULL
#define MOOSK_MALLOC
#define MOOSK_TAKES(n)
#define MOOSK_GUARDED_BY(x)
#endif

#endif /* MOOSK_ATTRS_H */
