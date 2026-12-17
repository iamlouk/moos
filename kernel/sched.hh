/* Minimal preemptive round-robin scheduler: heap-allocated tasks, kernel
 * tasks, wait queues, tick-based preemption. */
#ifndef SCHED_H
#define SCHED_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "moosk/string.hh" /* freestanding memset/memcpy (::memset) */

#include "moosk/attrs.hh"
#include "moosk.hh"
#include "vfs.hh"
namespace moos {

struct console; /* fwd: console.h includes us */
struct task;

/* The big scheduler lock (defined in sched.cc): guards the ready /
 * sleepers / dead / all-tasks lists, the per-cpu current/idle pick and
 * the waitq/scheduler-owned task fields below. Taken only with irqs
 * disabled, never recursive.
 *
 * Acquisition goes through this type, not a bare guard<spinlock>: it keeps
 * the per-cpu section depth the alloc guard checks, records the section's
 * entry site and enforces the permanent tripwires (per-cpu sanity, irqs
 * off, not recursive) on EVERY acquisition. */
struct MOOSK_LOCKABLE sched_lock_t {
  moosk::spinlock raw;
  void lock() MOOSK_ACQUIRE();
  void unlock() MOOSK_RELEASE();
};
extern sched_lock_t sched_lock;
/* true when this cpu has a sched_lock section open */
bool sched_lock_held(void);

/* The caller's irq mask, restored when the section closes. */
struct sched_irq_state {
  unsigned long ie;
  ~sched_irq_state();
};

/* RAII around sched_lock. Member order IS the irq discipline: `irq` is
 * declared first, so it is destroyed LAST and the section is released while
 * irqs are still off. The defaulted arguments are captured at the CALL site
 * (clang evaluates __builtin_FILE/LINE there), so the tripwires can name the
 * section that holds the lock. */
struct MOOSK_SCOPED_LOCKABLE sched_guard {
  sched_irq_state irq;
  moosk::guard<sched_lock_t> g;
  sched_guard(const char *file = __builtin_FILE(),
              unsigned line = __builtin_LINE()) MOOSK_ACQUIRE(&sched_lock);
  ~sched_guard() MOOSK_RELEASE();
};

/* Interactive console of the current task (its shell), for sh_printf. */
struct console *sched_con(void);
void sched_set_con(struct console *con);

/* Block queue: tasks sleeping on an event (uart rx, virtio, ...).
 * Zero-initialized = empty. head is only touched under sched_lock. */
struct waitq {
  struct task *head MOOSK_GUARDED_BY(sched_lock);
};

/* Sleeping lock (mutex): atomic flag + waitq, for resources whose
 * critical section SLEEPS (irq-off cannot make those atomic — see the
 * console tx region). The holder is recorded atomically WITH the claim
 * (the wait pred runs under sched_lock with irqs off), so there is
 * never a window where the lock is held but the owner is stale.
 * Permanent tripwires: recursive acquire and unlock-by-non-owner panic
 * instead of deadlocking or clearing the flag under the holder's feet.
 * A task waits on the waitq. The idle task must never wait (see
 * sched_may_block) and uses try_lock instead, retrying later: a
 * descheduled holder it shares its cpu with can only run once the idle
 * task stops spinning. A hart before its first pick may spin (bounded,
 * named panic), because its holder is always a task on another cpu; the
 * pre-scheduler boot context is single-threaded and takes the flag
 * directly (owner stays NULL). */
struct MOOSK_LOCKABLE sleep_lock {
  struct waitq wq;           /* blocked acquirers */
  bool busy = false;         /* held */
  struct task *owner = NULL; /* holder, recorded with the claim */
  unsigned depth = 0;        /* nested acquires (diagnostics) */
  moosk::strref name;        /* for tripwire messages */

  sleep_lock(moosk::strref n = "lock") : name(n) {}

  /* `where` defaults so guard<sleep_lock> (moosk.hh) can call the no-arg
   * lock()/unlock(); explicit call sites still pass their call-site tag. */
  void lock(moosk::strref where = "guard") MOOSK_ACQUIRE() MOOSK_MAY_BLOCK;
  void unlock(moosk::strref where = "guard") MOOSK_RELEASE();
  /* never blocks; like a spinlock's, deliberately unannotated */
  bool try_lock(moosk::strref where = "try") MOOSK_NO_BLOCK;
};

enum tstate {
  T_READY,
  T_RUNNING,
  T_WAIT,
  T_SLEEP,
  T_DEAD, /* on the graveyard list, reaped by the next runner */
};

/* Per-task env-like key/value config namespace (the moosk equivalent of
 * environment variables): inherited from the parent task on spawn,
 * mutated via the env syscalls / shell. Owning strings in a growable
 * table, so neither the key/value length nor the entry count is capped. */
struct task_env {
  moosk::string key;
  moosk::string val;
};

/* A task: kernel task (fn) or user task (aspace + userframe). Allocated
 * with `new` (the owning members need their ctor/dtor). Every field is
 * explicitly initialized: the tail used to be zeroed with a single
 * memset, which is invalid now that it holds moosk::string/buf objects. */
struct task {
  /* Shared, immutable: the task owns one reference and every snapshot
   * (switch log, ps/sched introspection) takes another, so a snapshot
   * never aliases a task that another hart is about to free. */
  moosk::refcnt<moosk::string> name;
  /* Numeric handle for the SPAWN/WAIT syscalls. Immutable once the task
   * is linked, so it can be read without sched_lock — but only on a task
   * that cannot be reaped (a held/zombie one), see sched_wait_task_id. */
  uint64_t id = 0;
  /* Spawner, set at link time; WAIT accepts a task only from its parent.
   * Guarded by sched_lock like the list links. */
  struct task *parent MOOSK_GUARDED_BY(sched_lock) = nullptr;
  moosk::string init_cwd;            /* cwd inherited by spawned user tasks */
  moosk::fn<void(struct task *)> fn; /* entry; captures any arg */
  void *sp = nullptr; /* saved stack pointer, arch switch frame */
  uint64_t wake_tick = 0;
  uint32_t trap_depth = 0; /* traps pending in THIS task's context */
  uint32_t irq_depth = 0;  /* irq handlers on THIS task's stack (trap_in_irq) */
  uint32_t run_ticks = 0;  /* ticks run without yielding (stall watchdog) */
  struct console *con = nullptr; /* interactive console (shell tasks) */
  void *aspace = nullptr;        /* user page tables; NULL = kernel map */
  /* true only for the task that created ->aspace (a spawned process).
   * Threads share the aspace but never own it: sys_exit destroys the
   * tables only for the owner, handing ownership to another live sharer
   * if any (see sched_aspace_handoff). */
  bool owns_aspace = false;
  /* capability mask (MOOSK_CAP_*), inherited on spawn/thread; kernel
   * tasks hold MOOSK_CAP_ALL. Only ever shrinks (CAP_DROP is
   * irreversible), so a plain read needs no lock. */
  uint64_t caps = 0;
  void *userframe = nullptr; /* first-entry trapframe (user tasks) */
  void *ctx = nullptr;       /* per-task private data (syscall fs ctx) */
  uint8_t *stack = nullptr;  /* heap block holding the task's stack */
  /* nominal stack size in bytes (stack block = stack_size - buddy header).
   * Defaults to the limits.sched.task_stack_kib stack; task_create_sized
   * spawns with a different size (e.g. run-js's bigger JS stack). */
  size_t stack_size = 0;
  enum tstate state MOOSK_GUARDED_BY(sched_lock) = T_READY;
  struct waitq exit_wq = {}; /* parent blocked in sched_wait_task */
  int exit_code MOOSK_GUARDED_BY(sched_lock) = 0;
  bool hold = false; /* reaper keeps the struct until it is waited on */
  bool exited MOOSK_GUARDED_BY(sched_lock) = false; /* task_die ran */
  bool bkl_held = false; /* big kernel lock (SMP stopgap): runs kernel code */
  bool is_idle = false;  /* per-cpu idle: never on the shared ready list */
  /* saved == the context in ->sp is a complete, resumable snapshot. A
   * task that is RUNNING right now has a stale ->sp (its current context
   * is not saved until its next task_switch), so it must not be picked
   * by another cpu: ready-list membership + !saved = pickable-later. Set
   * false whenever a task becomes enqueueable, true by task_switch right
   * after it stores ->sp. */
  bool saved MOOSK_GUARDED_BY(sched_lock) = false;
  /* cpu whose stack this task is currently executing on, -1 when parked.
   * Written only at the switch point (switch_to), which runs with irqs off
   * after the sched_lock section closed — hence no sched_lock guard. */
  int running_on = -1;
  struct waitq *wq MOOSK_GUARDED_BY(sched_lock) = nullptr;  /* while T_WAIT */
  struct task *next MOOSK_GUARDED_BY(sched_lock) = nullptr; /* list links */
  struct task *allnext MOOSK_GUARDED_BY(sched_lock) = nullptr;
  moosk::buf<struct task_env> env; /* inherited key/value config */
  /* SPAWN2 fd duplication: the spawner's fds to install into the new
   * task's fd table (child fds 3 and 4), copied under sched_lock at
   * creation; -1 = none. Set via task_create_user's dup params. */
  long dup_fd[2] = {-1, -1};
  struct vfs_file dup_file[2] = {};
  /* Base the user VA layout offsets are relative to: the placement base of
   * the task's image, or the platform's window base for a fixed-address
   * image (0 for a task without one). Set by the loader (kernel/elf.cc)
   * before the task first runs; threads inherit nothing (they share the
   * creator's address space and are never loaded). */
  uintptr_t uva_base = 0;
};

/* env-like per-task key/value config (sched.cc). A null val (default
 * strref) removes the key. Returns 0, -MOOSK_ENOENT (get of an unknown
 * key, or remove of one), -MOOSK_ENAMETOOLONG (key/value longer than the
 * env_list wire format can encode), -MOOSK_ENOSPC (no memory to grow the
 * table — there is no entry cap). */
int task_env_set(struct task *t, moosk::strref key, moosk::strref val);
moosk::strref task_env_get(struct task *t, moosk::strref key);

void sched_init(void);
/* per-cpu entry for secondary cpus (smp.cc); never returns */
void sched_secondary_init(void);
/* reschedule IPI handler (arch trap glue) */
void sched_ipi(void);
int task_create(moosk::strref name, moosk::fn<void(struct task *)> fn);
/* like task_create, but returns the new task (NULL on OOM) born held, for
 * a creator that wants to wait on it with sched_wait_task — the same shape
 * elf_run's user tasks use. Kernel tasks are plain tasks like any other. */
struct task *task_create_held(moosk::strref name,
                              moosk::fn<void(struct task *)> fn);
/* like task_create, but with a per-task stack size in bytes (>= MIN_TASK_STACK,
 * see sched.cc): the knob-sized stacks for tasks that need more room than the
 * default (run-js's QuickJS task uses limits.sched.js_task_stack_kib). */
int task_create_sized(moosk::strref name, moosk::fn<void(struct task *)> fn,
                      size_t stack_bytes);
/* argv_va is the USER virtual address of the guest argv[] array (the
 * loader already packed it onto the user stack) */
struct task *task_create_user(moosk::strref name, void *aspace, uintptr_t entry,
                              uintptr_t usp, int argc, uintptr_t argv_va,
                              bool wait, const long *dup_fd,
                              const struct vfs_file *dup_file);
/* thread: a task SHARING the creator's address space. ustack_top is the
 * top of a caller-mmap'd user stack; the entry gets arg in its a0.
 * owns_aspace stays false; join with sched_wait_task_id like a spawned
 * task (born held when wait=true). */
struct task *task_create_thread(moosk::strref name, void *aspace,
                                uintptr_t entry, uintptr_t arg,
                                uintptr_t ustack_top, bool wait);
/* called from sys_exit when the exiting task owns its aspace: if other
 * live tasks still share it (threads), hand ownership to one of them
 * (and clear ours) and return true — the caller must NOT destroy the
 * tables then. Returns false when the caller may destroy them now. */
bool sched_aspace_handoff(void *aspace);
void sched_task_exit(int code) __attribute__((noreturn));
/* block until t exits (foreground children); returns t's exit code */
int sched_wait_task(struct task *t) MOOSK_NONNULL(1) MOOSK_MAY_BLOCK;
/* block until the child with numeric id exits; returns its exit code,
 * -MOOSK_ENOENT when no task (live or zombie) has the id, -MOOSK_EPERM
 * when it exists but is not the caller's child. Wait exactly once per
 * spawned id. */
long sched_wait_task_id(uint64_t id) MOOSK_MAY_BLOCK;
/* Userspace futex (syscall backend): block on a 32-bit user word until
 * woken or its value changes. Returns 0 when woken, -MOOSK_EAGAIN when
 * *word != expected (checked atomically with the enqueue), -MOOSK_ETIMEDOUT
 * when timeout_ms (0 = forever) elapsed first. The word is keyed by the
 * caller's address space, so two tasks never share a futex. */
long sched_futex_wait(volatile uint32_t *word, uint32_t expected,
                      uint32_t timeout_ms) MOOSK_MAY_BLOCK;
/* Wake up to n waiters (n < 0: all) on the futex at addr in aspace;
 * returns how many were woken. */
long sched_futex_wake(void *aspace, uintptr_t addr, long n);
void sched_run(void) __attribute__((noreturn));

/* Block current task on w until pred(ctx) holds. The pred check and the
 * waitq enqueue happen in ONE sched_lock critical section, so a waker on
 * another hart cannot slip between them (no lost wakeups: the event
 * source flips the condition before sched_wake_all). pred may have side
 * effects (arming an irq source, acquiring a flag); it runs under
 * sched_lock with irqs off. Call with irqs disabled; returns with irqs
 * still disabled once pred() held. */
void sched_wait_until(struct waitq *w, bool (*pred)(void *ctx), void *ctx)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
/* Timed variant of sched_wait_until: block until pred(ctx) holds or
 * timeout_ms elapse (0 = forever). Returns true when pred held, false on
 * timeout. Manages irq state itself (call with irqs enabled). */
bool sched_wait_until_timeout(struct waitq *w, bool (*pred)(void *ctx),
                              void *ctx, uint32_t timeout_ms)
    MOOSK_NONNULL(1, 2) MOOSK_MAY_BLOCK;
/* Block current task for ~ms milliseconds. */
void sched_sleep_ms(uint32_t ms) MOOSK_MAY_BLOCK;
/* Cooperative round-robin rotation. */
void sched_yield(void) MOOSK_NO_BLOCK;
/* Timer irq entry (called from arch trap glue). */
void sched_tick(void) MOOSK_NO_BLOCK;

/* Wake all tasks blocked on w. Call from irq context or with irqs off. */
void sched_wake_all(struct waitq *w) MOOSK_NONNULL(1);
/* Wake all waiters of every waitq registered in a poller link list (see
 * vfs_poll_link in vfs.hh): the list walk and the wakes happen in ONE
 * sched_lock section, atomically with a concurrent poll disarm's unlink
 * — otherwise a waker could touch the poller's retired stack waitq.
 * Call from irq context or with irqs off, wherever fd readiness
 * changes (pipe data/space/EOF, console rx, ...). */
void sched_wake_pollers(struct vfs_poll_link *links) MOOSK_NONNULL(1);

/* Trap nesting, so drivers can poll instead of sleep inside irqs. */
void sched_trap_begin(void);
void sched_trap_end(void);

/* False in contexts that must never block on a waitq: no current task
 * (boot/secondary bring-up) or the per-cpu idle task. Callers spin on
 * their flag instead (e.g. sleep_lock). */
bool sched_may_block(void);
/* true when this cpu is running its idle task (the one context that may
 * never wait for a lock, see sched_may_block) */
bool sched_current_is_idle(void);

/* Big kernel lock (SMP stopgap): while >1 cpu is online, only ONE hart
 * may execute kernel code; the others must be in user mode or idling
 * (the idle task never holds the BKL). No-ops on single-cpu builds.
 * bkl_trap_begin(from_user): at trap entry, acquire unless the trap
 * came from S-mode (that context already holds it, or is idle/sched
 * code which is BKL-free). bkl_trap_end(from_user): before sret back
 * to user, release. The lock is dropped and re-taken across every
 * task switch, so blocking while holding it is fine. It is held with irqs
 * ENABLED (unlike a spinlock), so every ownership change — including the
 * task's bkl_held flag — happens in an irqs-off section: the scheduler reads
 * that pair from interrupt context (tick, resched IPI). */
void bkl_trap_begin(bool from_user, const char *origin);
void bkl_trap_end(bool from_user);
/* GUEST EXECUTION (in-kernel WASM via run-wasm): the BKL is RELEASED while
 * a task runs guest code, so the other harts can make progress (guest
 * execution must not hold the kernel lock). bkl_guest_begin drops the
 * current task's BKL (bkl_held=false — exactly the state a user task runs
 * in, so every switch/trap path already handles it); bkl_guest_end
 * re-acquires it. A preemption in between keeps the invariant: the switch
 * code drops/re-takes precisely according to bkl_held. Only call from
 * task context; the host-call surface reachable from guest code must be
 * BKL-free safe (own locks: console tx sleep_lock, buddy/mm locks). */
void bkl_guest_begin(void);
void bkl_guest_end(void);
bool sched_started(void);
moosk::strref sched_stack_owner(const void *p);
/* TRIPWIRE (permanent): the LIVE stack must belong to this_cpu()->current.
 * Called from every place that acts on the current task (scheduler entry
 * points, trap entry, console tx ownership). Once current goes stale the
 * scheduler stops switching and every per-task decision silently acts on
 * the wrong task, so this is the earliest possible catch. */
void sched_check_current(moosk::strref where);
struct task *sched_current(void);
/* The task whose stack contains p (the LIVE-stack owner), NULL if none.
 * Ground truth for "whose code is executing"; sched_current() agrees with
 * it at every task-context point (pc->current is published at the switch
 * point in switch_to, never early — see sched.cc). The walk runs under
 * sched_lock (see sched.cc):
 * another hart's tick frees reaped tasks concurrently, so a lockless
 * walk over the all-tasks list would be a use-after-free. Callers in
 * arbitrary context (e.g. con_putc per byte, possibly in an irq) are
 * fine — the lock/irq state is saved and restored internally. */
struct task *sched_stack_task(const void *p);
/* Last context switch on cpu, for tripwire reports. */
void sched_last_switch(unsigned cpu, moosk::strref *where, moosk::strref *prev,
                       moosk::strref *next, unsigned *seq);
void *sched_aspace(void); /* current task's user tables, NULL = kernel */
void *sched_ctx(void);    /* per-task private context (syscall fs) */
void sched_set_ctx(void *ctx);
moosk::strref sched_init_cwd(void); /* cwd this task was spawned with */

} /* namespace moos */

#endif /* SCHED_H */
