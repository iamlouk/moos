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
 * Lock annotations (clang -Wthread-safety, enforced via -Werror in the
 * kernel AND the userspace lib/app builds — kernel/Makefile,
 * lib/moosk/Makefile, user/Makefile): MOOSK_LOCKABLE marks a lock type,
 * MOOSK_ACQUIRE()/
 * MOOSK_RELEASE() on member functions acquire/release `this` (empty
 * argument list = this), MOOSK_SCOPED_LOCKABLE + pointer-taking ctor
 * with MOOSK_ACQUIRE(p) and empty MOOSK_RELEASE() dtor mark an RAII
 * guard, MOOSK_GUARDED_BY(x) marks a field guarded by capability x,
 * MOOSK_REQUIRES(...) marks a function that must be called holding the
 * capability. All no-ops on compilers without the attributes.
 *
 * Blocking annotations: clang -Wthread-safety has no "may block" notion,
 * so MOOSK_MAY_BLOCK / MOOSK_NO_BLOCK are recorded as annotate() strings
 * — no codegen effect, but present in the AST for a custom clang-tidy
 * rule (design in moos/scratch/r2-g-sched.md) that flags calls to
 * MAY_BLOCK functions from contexts that must never block (irq handlers,
 * idle, under sched_lock, ...).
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
#define MOOSK_LOCKABLE __attribute__((lockable))
#define MOOSK_SCOPED_LOCKABLE __attribute__((scoped_lockable))
#define MOOSK_ACQUIRE(...) __attribute__((acquire_capability(__VA_ARGS__)))
#define MOOSK_RELEASE(...) __attribute__((release_capability(__VA_ARGS__)))
#define MOOSK_REQUIRES(...) __attribute__((requires_capability(__VA_ARGS__)))
#define MOOSK_ASSERT_CAP(...) __attribute__((assert_capability(__VA_ARGS__)))
#define MOOSK_NO_TSA __attribute__((no_thread_safety_analysis))
#else
#define MOOSK_GUARDED_BY(x)
#define MOOSK_LOCKABLE
#define MOOSK_SCOPED_LOCKABLE
#define MOOSK_ACQUIRE(...)
#define MOOSK_RELEASE(...)
#define MOOSK_REQUIRES(...)
#define MOOSK_ASSERT_CAP(...)
#define MOOSK_NO_TSA
#endif
#if __has_attribute(counted_by)
/* enforceable with -fbounds-safety; homebrew clang 23.1.4 does not
 * accept the attribute yet, so annotate now and the checks turn on
 * when the toolchain does */
#define MOOSK_COUNTED_BY(p) __attribute__((counted_by(p)))
#else
#define MOOSK_COUNTED_BY(p)
#endif
#if __has_attribute(annotate)
/* blocking annotations: recorded as AST annotate() strings, no codegen
 * effect; consumed by a custom clang-tidy rule (see the design writeup
 * in moos/scratch/r2-g-sched.md). MOOSK_MAY_BLOCK = the function may
 * sleep/block the current task (waitq, sleep_lock, ...); MOOSK_NO_BLOCK
 * = returns promptly (never touches a waitq). */
#define MOOSK_MAY_BLOCK __attribute__((annotate("moosk_may_block")))
#define MOOSK_NO_BLOCK __attribute__((annotate("moosk_no_block")))
#else
#define MOOSK_MAY_BLOCK
#define MOOSK_NO_BLOCK
#endif
#else
#define MOOSK_NONNULL(...)
#define MOOSK_RET_NONNULL
#define MOOSK_MALLOC
#define MOOSK_TAKES(n)
#define MOOSK_GUARDED_BY(x)
#define MOOSK_LOCKABLE
#define MOOSK_SCOPED_LOCKABLE
#define MOOSK_ACQUIRE(...)
#define MOOSK_RELEASE(...)
#define MOOSK_REQUIRES(...)
#define MOOSK_ASSERT_CAP(...)
#define MOOSK_NO_TSA
#define MOOSK_MAY_BLOCK
#define MOOSK_NO_BLOCK
#endif

#endif /* MOOSK_ATTRS_H */
