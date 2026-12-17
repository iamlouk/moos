/* Round-robin scheduler, SMP with one big lock: one shared ready queue
 * guarded by sched_lock, one idle task PER CPU (never on the ready list).
 * The lock is NOT held across task_switch and all switches run with irqs
 * disabled, so a resumed context never inherits a held lock; task-context
 * resumes re-enable irqs themselves (trap resumes let sret/eret do it). */
#include <stdint.h>

#include "config.hh"
#include "console.hh"
#include "hal.hh"
#include "moosk.hh"
#include "moosk/moosk.hh"
#include "moosk/alloc.hh"
#include "moosk/printf.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "smp.hh"
#include "syscall.hh"
#include "time.hh"
#include "trap.hh"
#include "trapframe.hh"
#include "util.hh"
#include "vfs.hh"
namespace moos {

/* default kernel task stack size: the dhall limits.sched.task_stack_kib
 * knob (canonical in configs/schema.dhall, exposed as
 * cfg::sched_task_stack_kib); task_create_sized overrides it per task */
#define STACK_SIZE (cfg::sched_task_stack_kib * 1024)
/* buddy header stays below the block: usable = stack_size - STACK_HEADER */
#define STACK_HEADER 16
/* smallest stack a task may be spawned with (a trapframe plus the
 * trampoline frames must fit); spawning below this is a programmer error */
#define MIN_TASK_STACK (cfg::sched_min_task_stack_kib * 1024)
/* TRAPFRAME_SIZE comes from arch/$(ARCH)/trapframe.hh (static_assert'ed
 * against sizeof(struct trapframe) there) */

static struct task *tasks_all MOOSK_GUARDED_BY(sched_lock);
static struct task *tasks_all_tail MOOSK_GUARDED_BY(sched_lock);
/* next value for task::id; handed out under sched_lock in
 * task_link_locked, so ids are unique and never reused */
static uint64_t next_task_id = 1;
/* like sched_wake_all but wakes at most n waiters (n < 0: all); returns
 * the number woken. Defined with the wake helpers; used by the futexes. */
static long sched_wake_n(struct waitq *w, long n);
static struct task *dead MOOSK_GUARDED_BY(sched_lock);
static struct task *ready MOOSK_GUARDED_BY(sched_lock);
/* tail of the ready list, so ready_push_tail is O(1) (sched_lock held) */
static struct task *ready_tail MOOSK_GUARDED_BY(sched_lock);
static struct task *sleepers MOOSK_GUARDED_BY(sched_lock);
/* the big lock: guards ready/sleepers/dead/tasks_all/ticks and the
 * per-cpu current/idle pick. Taken only with irqs disabled. */
sched_lock_t sched_lock;
/* PER-CPU depth of open sched_lock sections: the alloc guard panics when the
 * buddy allocator is entered from inside one (task contexts take the buddy
 * lock irqs on, so nesting inverts and wedges SMP). alloc/free happen before
 * taking sched_lock, never inside. */
static uint64_t ticks; /* forward: the tripwires below stamp section age */
static unsigned sched_lock_depths[SMP_MAX_CPUS];
/* Where the open section on each cpu was entered (filled in by sched_guard),
 * so the tripwires can name the holder as well as the allocating site. */
static const char *sched_lock_where[SMP_MAX_CPUS];
static unsigned sched_lock_line[SMP_MAX_CPUS];
/* tick at which the open section was entered: a section opened long ago is a
 * leaked depth, not a live inversion */
static uint64_t sched_lock_opened[SMP_MAX_CPUS];
/* task that opened the section and the section's frame address: an alloc
 * under a section opened by ANOTHER task is a leaked depth, not an
 * inversion. */
static struct moos::task *sched_lock_owner[SMP_MAX_CPUS];
static uintptr_t sched_lock_sp[SMP_MAX_CPUS];
/* section site as a printable file name; never null */
static const char *sched_lock_site(unsigned slot) {
  return sched_lock_where[slot] ? sched_lock_where[slot] : "?";
}

/* Permanent tripwires, which must not deadlock if they fire (see the panic()
 * note in printk.cc): per-cpu sanity (a poisoned sscratch/tp lands here),
 * irqs off, and depth 0 (the lock is not reentrant). The irq state is sampled
 * BEFORE raw.lock() masks it — after the spin irqs are always off. */
void sched_lock_t::lock() MOOSK_ACQUIRE() {
  const bool irqs_on = hal::hal_irqs_enabled();
  raw.lock();
  const unsigned slot = this_cpu()->id; /* irqs off now: the slot is stable */
  if (slot >= SMP_MAX_CPUS || cpus[slot].id != slot)
    panic("sched: corrupt per-cpu (slot %u, poisoned sscratch/tp?)\n", slot);
  if (irqs_on)
    panic("sched: sched_lock taken with irqs enabled (cpu %u, caller %p)\n",
          slot, __builtin_return_address(0));
  if (sched_lock_depths[slot])
    panic("sched: RECURSIVE sched_lock acquisition (cpu %u, depth %u, held "
          "by %s:%u, caller %p)\n",
          slot, sched_lock_depths[slot], sched_lock_site(slot),
          sched_lock_line[slot], __builtin_return_address(0));
  sched_lock_depths[slot]++;
  sched_lock_where[slot] = "?";
  sched_lock_line[slot] = 0;
  sched_lock_opened[slot] = ticks;
  sched_lock_owner[slot] = this_cpu()->current;
}

void sched_lock_t::unlock() MOOSK_RELEASE() {
  const unsigned slot = this_cpu()->id; /* irqs still off: the section's cpu */
  if (slot >= SMP_MAX_CPUS || !sched_lock_depths[slot])
    panic("sched: sched_lock release without an open section (cpu %u, caller "
          "%p)\n",
          slot, __builtin_return_address(0));
  sched_lock_depths[slot]--;
  raw.unlock();
}

bool sched_lock_held(void) {
  const unsigned slot = this_cpu()->id;
  return slot < SMP_MAX_CPUS && sched_lock_depths[slot];
}

sched_irq_state::~sched_irq_state() { hal::hal_irq_restore(ie); }

sched_guard::sched_guard(const char *file, unsigned line)
    MOOSK_ACQUIRE(&sched_lock)
    : irq{hal::hal_irq_save()}, g(&sched_lock) {
  const unsigned slot = this_cpu()->id;
  sched_lock_where[slot] = file;
  sched_lock_line[slot] = line;
  sched_lock_sp[slot] = (uintptr_t)__builtin_frame_address(0);
}

sched_guard::~sched_guard() MOOSK_RELEASE() {}
/* BIG KERNEL LOCK (SMP stopgap): only one hart runs kernel code at a time. It
 * is dropped/re-taken across every task switch (blocking while holding it is
 * fine), is always the OUTERMOST lock (sched_lock/mm/p9 nest inside it; ISRs
 * never take it), and is a no-op on single-cpu builds. Unlike a spinlock it is
 * held with irqs ENABLED, so ownership changes only from an irqs-off section —
 * which is what keeps (held, owner) consistent with task->bkl_held for the
 * scheduler. */
struct bkl_state {
  volatile unsigned char held;
  const void *owner; /* this_cpu() of the holder; valid while held */
};
static struct bkl_state bkl;
/* Per-cpu BKL wait counters (per_cpu has a fixed asm-visible layout, so they
 * live in a side table). Spinning on the BKL is the allowed polling exception;
 * the `bkl` command shows the contention. */
struct bkl_stat {
  uint64_t acquires;  /* successful acquisitions */
  uint64_t spins;     /* total failed test-and-sets while held elsewhere */
  uint64_t max_spins; /* worst single acquisition's spin count */
};
static struct bkl_stat bkl_stats[SMP_MAX_CPUS];
/* TRIPWIRE: a BKL ownership change with irqs on lets a tick in between "lock
 * freed" and "bkl_held cleared", and the scheduler then releases an already
 * free BKL for a task that still claims it (round-17 unlock-by-non-owner). */
static void bkl_check_irqs_off(const char *what) MOOSK_NO_TSA;
static void bkl_check_irqs_off(const char *what) {
  if (hal::hal_irqs_enabled()) {
    struct task *t = this_cpu()->current;
    panic("bkl: %s with irqs enabled (cpu %u, current %v, bkl_held %d, "
          "caller %p)\n",
          what, this_cpu()->id,
          t ? t->name->arg() : moosk::strref("none").arg(),
          t ? (int)t->bkl_held : -1, __builtin_return_address(0));
  }
}
static void bkl_acquire(void) MOOSK_NO_TSA;
static void bkl_acquire(void) {
  if (smp_ncpus() <= 1)
    return;
  bkl_check_irqs_off("acquire");
  struct bkl_stat *st = &bkl_stats[this_cpu()->id];
  st->acquires++;
  uint64_t spins = 0;
  /* TRIPWIRE (permanent): a hart re-acquiring the BKL it already holds spins
   * forever; irqs are off, so the owner token is always this hart's. */
  if (__atomic_load_n(&bkl.held, __ATOMIC_ACQUIRE) && bkl.owner == this_cpu())
    panic("bkl: recursive acquire (cpu %u, bkl_held %d, caller %p)\n",
          this_cpu()->id, (int)this_cpu()->current->bkl_held,
          __builtin_return_address(0));
  /* allowed-exception spin (irqs off, held only for short critical
   * sections); relax hint only — still counted, still a spin */
  while (__atomic_test_and_set(&bkl.held, __ATOMIC_ACQUIRE)) {
    spins++;
    moosk_cpu_relax();
  }
  __atomic_store_n(&bkl.owner, this_cpu(), __ATOMIC_RELEASE);
  __atomic_thread_fence(__ATOMIC_ACQUIRE);
  st->spins += spins;
  if (spins > st->max_spins)
    st->max_spins = spins;
}
static void bkl_release(void) MOOSK_NO_TSA;
static void bkl_release(void) {
  if (smp_ncpus() <= 1)
    return;
  /* TRIPWIRE (permanent): releasing a lock that is free or held by another
   * hart means the task's bkl_held and the lock disagree. Name the task and
   * the caller, not just "non-owner" — that is what identifies the re-entry
   * path (see bkl_check_irqs_off). */
  if (!__atomic_load_n(&bkl.held, __ATOMIC_ACQUIRE) ||
      bkl.owner != this_cpu()) {
    struct task *t = this_cpu()->current;
    panic("bkl: release of a lock held by %p (held %u, cpu %u, current %v, "
          "bkl_held %d, caller %p)\n",
          bkl.owner, (unsigned)bkl.held, this_cpu()->id,
          t ? t->name->arg() : moosk::strref("none").arg(),
          t ? (int)t->bkl_held : -1, __builtin_return_address(0));
  }
  __atomic_store_n(&bkl.owner, nullptr, __ATOMIC_RELEASE);
  __atomic_thread_fence(__ATOMIC_RELEASE);
  __atomic_clear(&bkl.held, __ATOMIC_RELEASE);
}
/* arch switch frame build/switch, see arch/$(ARCH)/switch.S.
 * task_switch(&old_sp, new_sp, new_root, per_cpu, &old->saved): the
 * per_cpu argument is the per_cpu of the cpu we switch on (rv64 arms
 * sscratch from it, x86_64 loads TSS.RSP0 from its kstack_top field);
 * saved is set true once the outgoing context is complete. */
extern "C" void *task_sp_init(void *stack_top, void *entry);
extern "C" void task_switch(void **old_sp, void *new_sp, uintptr_t new_root,
                            struct per_cpu *pc, bool *old_saved);

static void task_trampoline(void);
static void idle(struct task *t);
static void wake_locked(struct waitq *w) MOOSK_REQUIRES(sched_lock);
long sched_tick_ms = cfg::sched_tick_ms;
long sched_stall_ms = cfg::sched_stall_ms;
static bool started;
static void *boot_sp[SMP_MAX_CPUS];

/* Last context switch per cpu: (prev, next, where), indexed by
 * this_cpu()->id — what turns a silent SMP wedge into a one-line
 * diagnosis naming the switch that published the now-wrong current.
 * The names are WEAK refs: a dead task's name allocation must not be kept
 * alive by this log (weakref::get() is check-then-use, so an expired
 * entry just prints as "-"). */
struct sw_rec {
  moosk::weakref<moosk::string> prev, next; /* never dangling */
  moosk::strref where;
  unsigned seq;
};
static struct sw_rec sw_log[SMP_MAX_CPUS];
static void note_switch(moosk::strref where, per_cpu *pc, struct task *prev,
                        struct task *next) {
  struct sw_rec *r = &sw_log[pc->id];
  /* an EMPTY ref for "no task" (boot/secondary context), never a
   * placeholder string: allocating one here would make the free happen
   * at the NEXT switch instead of now, which shows up as a phantom
   * outstanding allocation in the heap accounting. */
  r->prev = prev ? moosk::weakref<moosk::string>(prev->name)
                 : moosk::weakref<moosk::string>();
  r->next = next ? moosk::weakref<moosk::string>(next->name)
                 : moosk::weakref<moosk::string>();
  r->where = where;
  r->seq++;
}

/* Detach every switch-log entry that still observes t's name, so a dead
 * task's name allocation is not kept alive by a debug facility. Called with
 * sched_lock held (note_switch writes the entries there); the detached weak
 * counts are released by the CALLER after unlocking, because release_weak
 * can free and free takes the buddy lock. `out` must have room for
 * 2 * SMP_MAX_CPUS entries overall and is expected to be default
 * constructed: untouched slots stay empty and release nothing. `*n` is the
 * array's write cursor and must be carried ACROSS tasks — restarting it per
 * task overwrote the previous task's entries, and that release_weak would
 * have run under the lock. */
static void sw_log_forget_locked(struct task *t,
                                 moosk::weakref<moosk::string> *out,
                                 unsigned *n) MOOSK_REQUIRES(sched_lock) {
  for (unsigned c = 0; c < SMP_MAX_CPUS; c++) {
    if (sw_log[c].prev.a == t->name.a)
      out[(*n)++] = moosk::move(sw_log[c].prev);
    if (sw_log[c].next.a == t->name.a)
      out[(*n)++] = moosk::move(sw_log[c].next);
  }
}

/* THE one place a context switch happens: validate the incoming snapshot,
 * publish it as this cpu's current, then switch. Publishing here (not in
 * pick_next_locked) keeps pc->current the live stack's owner at every
 * C-observable point: only asm runs between the publish and the stack change.
 * TRIPWIRE: next->sp must be a saved frame inside next's OWN stack — a stale
 * sp resumes the wrong context and every per-task decision then acts on the
 * wrong task. */
static void switch_to(moosk::strref where, per_cpu *pc, struct task *prev,
                      struct task *next, bool *saved) {
  uintptr_t sp = (uintptr_t)next->sp;
  if (sp < (uintptr_t)next->stack ||
      sp >= (uintptr_t)next->stack + next->stack_size)
    panic("sched: switch to %v with sp %p outside its stack [%p,%p) "
          "(from %v, cpu %u, at %v)\n",
          next->name->arg(), (void *)sp, (void *)next->stack,
          (void *)(next->stack + next->stack_size),
          prev ? prev->name->arg() : moosk::strarg{"-", 1}, pc->id,
          where.arg());
  note_switch(where, pc, prev, next);
  /* TRIPWIRE: the publish below must land on THIS hart's per_cpu — a caller
   * that cached pc across a blocking call (task_die) can migrate. Irqs are
   * off here, so this_cpu() is stable. */
  if (pc != this_cpu())
    panic("sched: switch with stale per_cpu %p (cpu %u, this %p, at %v)\n",
          (void *)pc, pc->id, (void *)this_cpu(), where.arg());
  /* TRIPWIRE: a section cannot survive a switch (it runs irqs off), so a
   * depth left over here leaked and wedges later allocations. */
  if (sched_lock_depths[pc->id])
    panic("sched: switch at %v with sched_lock section %s:%u still open "
          "(cpu %u, depth %u)\n",
          where.arg(), sched_lock_site(pc->id), sched_lock_line[pc->id], pc->id,
          sched_lock_depths[pc->id]);
  /* TRIPWIRE (permanent): one task on two harts corrupts its stack and
   * makes every per-task flag (bkl_held, trap_depth) lie — the family the
   * bkl and alloc tripwires report from far away. */
  if (next->running_on != -1 && next->running_on != (int)pc->id)
    panic("sched: %v switches in on cpu %u while running on cpu %d "
          "(at %v)\n",
          next->name->arg(), pc->id, next->running_on, where.arg());
  next->running_on = (int)pc->id;
  if (prev)
    prev->running_on = -1;
  /* publish the incoming task as current exactly at the switch point (see
   * above); kstack_top travels with it (trap_entry reads it per trap) */
  pc->current = next;
  pc->kstack_top = next->stack + next->stack_size - STACK_HEADER;
  /* prev == NULL is the boot/secondary context: it has no task, so its
   * outgoing sp goes to the per-cpu boot slot (never resumed) */
  void **old_sp = prev ? &prev->sp : &boot_sp[pc->id];
  task_switch(old_sp, next->sp, hal::aspace_root(next->aspace), pc, saved);
}

/* arch switch frame build/switch, see arch/$(ARCH)/switch.S.
 * task_switch saves the outgoing context on the outgoing stack while
 * its aspace is still active, THEN switches to the incoming root table,
 * THEN loads the incoming context — the incoming stack may be a user
 * stack mapped only in the incoming aspace. */

/* saved is NOT touched here: it marks whether ->sp holds a complete,
 * resumable snapshot (set by task_switch and for fresh tasks; cleared
 * when a context becomes live at pick or at block-commit). A task on
 * the ready list is only PICKED once its saved snapshot exists. */
static void ready_push_tail(struct task *t) MOOSK_REQUIRES(sched_lock) {
  t->next = NULL;
  if (ready_tail)
    ready_tail->next = t;
  else
    ready = t;
  ready_tail = t;
}

/* TRIPWIRE (permanent): pc->current must be the task whose stack we are
 * actually running on; once stale, every per-task decision silently acts
 * on the wrong task. Sound at every call site because the publish in
 * switch_to happens with irqs off, and this check runs with irqs off too —
 * a tick between the this_cpu() and current loads could otherwise migrate
 * us and read the OLD cpu's current (false panic under -smp 4 + load). */
void sched_check_current(moosk::strref where) MOOSK_NO_TSA;
void sched_check_current(moosk::strref where) {
  uint64_t ie = hal::hal_irq_save();
  per_cpu *pc = this_cpu();
  if (pc->current) {
    uintptr_t sp = (uintptr_t)&pc;
    if (sp < (uintptr_t)pc->current->stack ||
        sp >= (uintptr_t)pc->current->stack + pc->current->stack_size)
      panic("sched: stale current %v (state %d), real %v (cpu %u, at %v, "
            "lastsw %v->%v@%u#%u/%v)\n",
            pc->current->name->arg(), (int)pc->current->state,
            sched_stack_owner(&pc).arg(), pc->id, where.arg(),
            sw_log[pc->id].prev.get() ? sw_log[pc->id].prev.get()->arg()
                                      : moosk::strarg{"-", 1},
            sw_log[pc->id].next.get() ? sw_log[pc->id].next.get()->arg()
                                      : moosk::strarg{"-", 1},
            pc->id, sw_log[pc->id].seq, sw_log[pc->id].where.arg());
  }
  hal::hal_irq_restore(ie);
}

/* pick this cpu's next task: the oldest READY one with a saved context, else
 * its idle. A task whose context is still live (saved == false) stays on the
 * list — picking it would resume a stale sp while it still runs here. Marks
 * the pick running; pc->current is published later, in switch_to. */
static struct task *pick_next_locked(void) MOOSK_REQUIRES(sched_lock) {
  per_cpu *pc = this_cpu();
  /* TRIPWIRE: pc->current must be the stack we actually run on; once stale
   * every per-task decision silently acts on the wrong task. */
  sched_check_current("pick_next");
  struct task **pp = &ready;
  struct task *t = NULL;
  while (*pp) {
    if ((*pp)->saved) {
      t = *pp;
      *pp = t->next;
      t->next = NULL;
      /* keep the tail pointer honest when the picked task was the tail
       * (walk only in that case — pushes stay O(1)) */
      if (t == ready_tail) {
        ready_tail = ready;
        while (ready_tail && ready_tail->next)
          ready_tail = ready_tail->next;
      }
      break;
    }
    pp = &(*pp)->next;
  }
  if (!t) {
    t = pc->idle; /* never NULL once the cpu's idle exists */
  }
  /* TRIPWIRE (permanent): only a READY task may be picked; picking anything
   * else means it was left on the ready list in another state (idle keeps
   * T_RUNNING while it runs, it is never on the list). */
  if (!t->is_idle && t->state != T_READY)
    panic("sched: picked %v in state %d (cpu %u, saved %d)\n", t->name->arg(),
          (int)t->state, pc->id, (int)t->saved);
  /* corruption tripwire: a task with no entry function or no stack must
   * never be picked (a zeroed fn made harts jump to 0) */
  if (!t->fn || !t->stack || t->name->empty()) {
    pr_err("sched: corrupt task %p: name=%v fn=%p stack=%p state=%d sp=%p\n",
           (void *)t, t->name->arg(), (void *)t->fn.invoke, (void *)t->stack,
           (int)t->state, t->sp);
    panic("sched: corrupt task picked");
  }
  t->state = T_RUNNING;
  t->saved = false; /* the context in ->sp is now live on this cpu */
  /* pc->current is NOT published here: switch_to publishes it at the
   * switch point, keeping current == live-stack owner at every
   * C-observable point (the stale-current window is gone) */
  return t;
}

/* heap-allocate a task with its own stack block; NULL if OOM.
 * NO locks here, and it must stay that way: the buddy allocator lock is
 * taken by task context with irqs ENABLED. Taking it inside a
 * sched_lock critical section inverts against it (a tick irq nested on
 * the buddy holder spins on sched_lock while the reaper under sched_lock
 * spins on buddy_lock — the -smp wedge). Alloc/free BEFORE taking
 * sched_lock, never inside. */
static struct task *task_new(moosk::strref name, size_t stack_bytes) {
  /* TRIPWIRE (permanent): a stack too small for a trapframe plus the
   * trampoline frames is a spawn-site bug, not an OOM */
  if (stack_bytes < MIN_TASK_STACK)
    panic("sched: task stack %zu bytes < MIN_TASK_STACK %d\n", stack_bytes,
          (int)MIN_TASK_STACK);
  struct task *t = new task();
  if (!t)
    return NULL;
  t->stack_size = stack_bytes;
  t->stack = (uint8_t *)moosk_alloc_aligned(stack_bytes - STACK_HEADER,
                                            16); /* one exact block */
  if (!t->stack) {
    delete t;
    return NULL;
  }
  t->name = moosk::refcnt<moosk::string>(name);
  return t;
}

/* link a freshly allocated task into the all-tasks list.
 * Call with sched_lock held. */
static void task_link_locked(struct task *t) MOOSK_REQUIRES(sched_lock) {
  t->id = next_task_id++;
  t->parent = sched_current(); /* NULL only before the scheduler runs */
  t->allnext = NULL;
  if (tasks_all_tail)
    tasks_all_tail->allnext = t;
  else
    tasks_all = t;
  tasks_all_tail = t;
}

/* make a fresh kernel task runnable from its trampoline (sched_lock held) */
static void task_start(struct task *t, moosk::fn<void(struct task *)> fn)
    MOOSK_REQUIRES(sched_lock) {
  t->fn = fn;
  t->state = T_READY;
  t->bkl_held = true;   /* kernel task: takes the BKL when switched in */
  t->con = sched_con(); /* inherit the spawner's console, like user tasks */
  t->sp = task_sp_init(t->stack + t->stack_size - STACK_HEADER,
                       (void *)task_trampoline);
  ready_push_tail(t);
  t->saved = true; /* task_sp_init built a complete context */
}

/* per-cpu idle task: runs when the shared ready queue is empty, so it
 * is NEVER on the ready list. t comes from task_new (allocated OUTSIDE
 * sched_lock, see task_new). sched_lock held. */
static void idle_new(struct per_cpu *pc, struct task *t)
    MOOSK_REQUIRES(sched_lock) {
  if (!t)
    panic("sched: no memory for idle\n");
  task_link_locked(t);
  t->fn = idle;
  t->is_idle = true;
  t->saved = true; /* task_sp_init built a complete context */
  t->state = T_READY;
  t->sp = task_sp_init(t->stack + t->stack_size - STACK_HEADER,
                       (void *)task_trampoline);
  pc->idle = t;
}

/* env-like key/value config: growable table in struct task, inherited
 * from the spawning (current) task. The env_list syscall encodes the
 * lengths as u16, so that is the real (wire format) limit on a key or
 * value — not an arbitrary buffer cap. */
#define TASK_ENV_LEN_MAX 0xffffu
#define TASK_ENV_MIN_CAP                                                       \
  cfg::sched_env_min_cap /* first size; doubles from there */

/* make room for one more entry; false = out of memory. The table grows
 * on demand (no entry cap), so ENOSPC can only mean "cannot allocate".
 * Grown through a fresh buf so a failed allocation is detectable: the
 * allocator returns NULL instead of throwing. */
static bool env_reserve(struct task *t) {
  if (t->env.size() < t->env.cap())
    return true;
  unsigned ncap = t->env.cap() ? t->env.cap() * 2 : TASK_ENV_MIN_CAP;
  moosk::buf<struct task_env> grown(ncap);
  if (!grown.data())
    return false;
  for (unsigned i = 0; i < t->env.size(); i++)
    grown.push(moosk::move(t->env[i]));
  t->env = moosk::move(grown);
  return true;
}

int task_env_set(struct task *t, moosk::strref key, moosk::strref val) {
  if (key.size() > TASK_ENV_LEN_MAX ||
      (val.data() && val.size() > TASK_ENV_LEN_MAX))
    return MOOSK_ENAMETOOLONG;
  for (unsigned i = 0; i < t->env.size(); i++) {
    if (t->env[i].key.ref() != key)
      continue;
    if (!val.data()) { /* remove: shift the tail down, release the slot */
      for (unsigned j = i; j + 1 < t->env.size(); j++)
        t->env[j] = moosk::move(t->env[j + 1]);
      t->env[t->env.size() - 1] = task_env{}; /* release the strings */
      t->env.pop();
      if (t->env.empty()) /* an empty table holds no memory */
        t->env = moosk::buf<struct task_env>();
      return 0;
    }
    t->env[i].val = val;
    return 0;
  }
  if (!val.data())
    return MOOSK_ENOENT;
  if (!env_reserve(t))
    return MOOSK_ENOSPC;
  struct task_env e;
  e.key = key;
  e.val = val;
  t->env.push(moosk::move(e));
  return 0;
}

moosk::strref task_env_get(struct task *t, moosk::strref key) {
  for (unsigned i = 0; i < t->env.size(); i++)
    if (t->env[i].key.ref() == key)
      return t->env[i].val.ref();
  return moosk::strref();
}

/* copy the current (parent) task's env into a fresh task; no parent (idle
 * at sched_init) = empty env. Copies strings, i.e. ALLOCATES, so it must
 * run outside sched_lock (see task_new). Safe without the lock: the
 * parent is this cpu's running task and only it mutates its own env.
 * No OOM channel here (unlike task_env_set): a failed copy is fatal, like
 * the init_cwd copy on the same path. */
static void task_env_inherit(struct task *t) {
  struct task *cur = this_cpu()->current;
  if (!cur)
    return;
  for (unsigned i = 0; i < cur->env.size(); i++) {
    struct task_env e;
    e.key = cur->env[i].key.ref();
    e.val = cur->env[i].val.ref();
    t->env.push(moosk::move(e));
  }
}

/* poke the other online cpus so they re-check the ready list */
static void kick_others(void) {
  unsigned self = this_cpu()->id;
  for (unsigned i = 0; i < smp_ncpus(); i++)
    if (i != self && smp_cpu_online(i))
      hal::mach_ipi_resched(i);
}

/* Common creation path for EVERY task (kernel fn, user, thread — there is
 * no special "shell"/"wasm" kind): allocate and inherit OUTSIDE sched_lock
 * (alloc + string copies take the buddy lock, never under sched_lock),
 * then link + start under it. kernel=true gets CAP_ALL (trusted); user
 * tasks inherit the creator's caps. */
static struct task *task_create_base(moosk::strref name, bool kernel,
                                     size_t stack_bytes) {
  struct task *t = task_new(name, stack_bytes); /* alloc OUTSIDE sched_lock */
  if (!t)
    return NULL;
  struct task *creator = sched_current();
  if (creator)
    t->init_cwd = task_cwd(); /* inherited cwd, copied into the task */
  task_env_inherit(t); /* copies strings: allocates, so outside the lock */
  t->caps = kernel ? MOOSK_CAP_ALL /* kernel tasks are trusted */
                   : (creator ? creator->caps : 0); /* caps inherit like env */
  return t;
}

/* create a plain kernel task; wait=true is for a creator that will
 * sched_wait_task it (born held, exactly like elf_run's user children) */
static struct task *task_create_fn(moosk::strref name,
                                   moosk::fn<void(struct task *)> fn, bool wait,
                                   size_t stack_bytes) {
  struct task *t = task_create_base(name, /*kernel=*/true, stack_bytes);
  if (!t)
    return NULL;
  hal::hal_irq_disable();
  {
    sched_guard g;
    task_link_locked(t);
    t->hold = wait; /* reaper holds it for sched_wait_task */
    task_start(t, moosk::move(fn));
  }
  hal::hal_irq_enable();
  kick_others();
  return t;
}

int task_create(moosk::strref name, moosk::fn<void(struct task *)> fn) {
  return task_create_fn(name, moosk::move(fn), false, STACK_SIZE)
             ? 0
             : MOOSK_ENOMEM;
}

struct task *task_create_held(moosk::strref name,
                              moosk::fn<void(struct task *)> fn) {
  return task_create_fn(name, moosk::move(fn), true, STACK_SIZE);
}

int task_create_sized(moosk::strref name, moosk::fn<void(struct task *)> fn,
                      size_t stack_bytes) {
  return task_create_fn(name, moosk::move(fn), false, stack_bytes)
             ? 0
             : MOOSK_ENOMEM;
}

/* switch to the picked task. Irqs off, sched_lock NOT held: the lock is
 * taken for the list manipulation only, never across task_switch. */
static void reschedule(void) {
  per_cpu *pc = this_cpu();
  struct task *prev = pc->current;
  struct task *next;
  {
    sched_guard g;
    /* the idle task stays RUNNING on its cpu: it must never sit on the
     * shared ready list (another cpu would pick and run it too) */
    if (prev->state == T_RUNNING && prev != pc->idle) {
      prev->state = T_READY;
      ready_push_tail(prev);
    }
    next = pick_next_locked();
  }
  if (next != prev) {
    /* BKL: drop across the switch, the incoming task re-takes it */
    if (prev->bkl_held)
      bkl_release();
    if (next->bkl_held)
      bkl_acquire();
    switch_to("reschedule", pc, prev, next, &prev->saved);
  }
  sched_check_current("reschedule");
}

/* dead tasks run on their own stacks, so they cannot free themselves:
 * they go on the graveyard list and another cpu's runner reaps them. */
static void task_die(int code) {
  struct task *next;
  /* A task that allocated its per-task ctx (syscall fs state) destroys it on
   * EVERY exit path, before it is marked dead: the destroy may block (9p
   * clunk) and a dead task must never block. It reschedules, so pc/prev are
   * captured after the hook with irqs off (callers enter irqs off; the hook
   * may re-enable them). */
  if (void *ctx = sched_ctx()) {
    sys_task_ctx_destroy(ctx);
    sched_set_ctx(NULL);
  }
  hal::hal_irq_disable();
  per_cpu *pc = this_cpu();
  struct task *prev = pc->current;
  {
    sched_guard g;
    /* TRIPWIRE (permanent): a running task cannot be parked on a waitq; a set
     * wq means its links are still in the queue we are about to abandon. */
    if (prev->wq)
      panic("sched: dying %v is still on a waitq (cpu %u)\n", prev->name->arg(),
            pc->id);
    prev->state = T_DEAD; /* never resumes */
    prev->exited = true;
    prev->exit_code = code;
    wake_locked(&prev->exit_wq); /* unblock a waiting parent */
    prev->next = dead;
    dead = prev;
    next = pick_next_locked();
  }
  if (prev->bkl_held)
    bkl_release(); /* dying task drops the BKL for good */
  if (next->bkl_held)
    bkl_acquire();
  switch_to("die", pc, prev, next, &prev->saved);
  __builtin_unreachable();
}

/* current task ends (syscall exit / user fault kill); never resumes */
void sched_task_exit(int code) __attribute__((noreturn));
void sched_task_exit(int code) {
  hal::hal_irq_disable();
  task_die(code);
  __builtin_unreachable();
}

/* block the current task until t exits; returns t's exit code. Only
 * the spawner may call this, exactly once. */
struct wait_exit {
  struct task *t;
  int code;
};

/* pred: runs under sched_lock — grabbing the exit code and releasing
 * the reaper hold must be atomic, otherwise another hart can reap (==
 * free) t between hold=false and the code read */
static bool exited_pred(void *ctx) MOOSK_REQUIRES(sched_lock) {
  struct wait_exit *we = (struct wait_exit *)ctx;
  if (!we->t->exited)
    return false;
  we->code = we->t->exit_code;
  we->t->hold = false; /* reaper may free t from here on */
  return true;
}

int sched_wait_task(struct task *t) {
  struct wait_exit we = {t, 0};
  uint64_t ie = hal::hal_irq_save();
  sched_wait_until(&t->exit_wq, exited_pred, &we);
  hal::hal_irq_restore(ie);
  return we.code;
}

/* WAIT syscall: block until the child with numeric id exits. The lookup
 * and the reaper-hold flip happen in ONE sched_lock section, so the task
 * cannot be reaped (== freed) between the two. Children created by the
 * SPAWN syscall are born held (elf_run passes wait=true), so the id the
 * spawner got back stays valid until this wait releases the hold; wait
 * exactly once per id. */
long sched_wait_task_id(uint64_t id) {
  struct task *t = NULL;
  long rc = 0;
  uint64_t ie = hal::hal_irq_save();
  {
    sched_guard g;
    for (t = tasks_all; t; t = t->allnext)
      if (t->id == id)
        break;
    if (!t)
      rc = MOOSK_ENOENT;
    else if (t->parent != sched_current())
      rc = MOOSK_EPERM;
    else
      t->hold = true; /* reaper must not free t before we wait on it */
  }
  hal::hal_irq_restore(ie);
  if (rc)
    return rc;
  return sched_wait_task(t); /* manages its own irq state */
}

/* Userspace futexes: wait/wake on a 32-bit word keyed by (aspace, addr).
 * The value check and the enqueue happen in ONE sched_lock section and a
 * waker only touches tasks already on the bucket list, so no wake can slip
 * between them — no lost wakeups. The kernel never writes the word; a woken
 * waiter that re-checks a changed value reports EAGAIN and retries. */
/* futex waitq hash buckets: the dhall limits.sched.futex_buckets knob */
static struct waitq futex_buckets[cfg::sched_futex_buckets];
static struct waitq *futex_bucket(const void *aspace, uintptr_t addr) {
  uint32_t h = (uint32_t)(uintptr_t)aspace ^ (uint32_t)(addr >> 2);
  h *= 2654435761u;
  return &futex_buckets[(h ^ (h >> 16)) % cfg::sched_futex_buckets];
}

struct futex_ctx {
  volatile uint32_t *word;
  uint32_t expected;
  struct task *self;
  uint64_t deadline_ms;    /* wall clock (time_uptime_ms); 0 = no timeout */
  uint64_t deadline_ticks; /* tick wake for the above; may fire early
                            * under SMP (ticks++ runs per hart), the pred
                            * re-checks the wall clock and re-arms */
  bool mismatch, timed_out;
};

/* pred: runs under sched_lock in the WAITER's own context (its address
 * space is active there), so the user word can be read directly. */
static bool futex_pred(void *vctx) MOOSK_REQUIRES(sched_lock) {
  struct futex_ctx *c = (struct futex_ctx *)vctx;
  if (c->deadline_ms) {
    /* (re-)arm the tick wake every pass: wake_one_locked clears
     * wake_tick, so after an early wake we must arm it again */
    c->self->wake_tick = c->deadline_ticks;
    if (time_uptime_ms() >= c->deadline_ms) {
      c->timed_out = true;
      return true;
    }
  }
  if (__atomic_load_n(c->word, __ATOMIC_ACQUIRE) != c->expected) {
    c->mismatch = true;
    return true;
  }
  return false;
}

long sched_futex_wait(volatile uint32_t *word, uint32_t expected,
                      uint32_t timeout_ms) {
  /* irqs off for the current/aspace snapshot and the whole arm+block: a tick
   * in between would migrate this task and key the bucket on the wrong
   * address space. Save/restore, not disable/enable: a caller that ran with
   * irqs off must not get them re-enabled. */
  uint64_t ie = hal::hal_irq_save();
  struct task *cur = sched_current();
  struct futex_ctx ctx = {word, expected, cur, 0, 0, false, false};
  if (timeout_ms) {
    ctx.deadline_ms = time_uptime_ms() + timeout_ms;
    ctx.deadline_ticks =
        ticks + (timeout_ms + sched_tick_ms - 1) / sched_tick_ms;
  }
  struct waitq *w = futex_bucket(cur->aspace, (uintptr_t)word);
  sched_wait_until(w, futex_pred, &ctx);
  hal::hal_irq_restore(ie);
  if (ctx.mismatch)
    return MOOSK_EAGAIN;
  if (ctx.timed_out)
    return MOOSK_ETIMEDOUT;
  return 0;
}

long sched_futex_wake(void *aspace, uintptr_t addr, long n) {
  /* sched_wake_n's sched_guard requires irqs off (same rule as
   * sched_wake_all); the syscall path runs with irqs enabled */
  uint64_t ie = hal::hal_irq_save();
  long rc = sched_wake_n(futex_bucket(aspace, addr), n);
  hal::hal_irq_restore(ie);
  return rc;
}

/* first entry of a fresh task: current is us */
void task_trampoline(void) {
  hal::hal_irq_enable();
  this_cpu()->current->fn(this_cpu()->current);
  hal::hal_irq_disable();
  task_die(0);
  __builtin_unreachable();
}

/* unlink exited tasks from the graveyard and all-tasks lists. sched_lock
 * held. Held tasks (a parent still in sched_wait_task) stay. FREED
 * MEMORY IS NOT RELEASED HERE: free() takes the buddy lock, which must
 * never happen under sched_lock (irq-inversion wedge, see task_new) —
 * the caller chains the unlinked tasks onto *freelist and frees them
 * after the lock, still with irqs off. */
static void reap_dead_locked(struct task **freelist,
                             moosk::weakref<moosk::string> *gone)
    MOOSK_REQUIRES(sched_lock) {
  unsigned ngone = 0; /* gone[] cursor: one array, many tasks */
  struct task **pp = &dead;
  while (*pp) {
    struct task *t = *pp;
    /* hold: zombie released by the waiter. !saved: the task is still running
     * its last instructions (task_die before its own task_switch) and must not
     * lose its stack under its feet — waking the parent clears the hold. */
    if (t->hold || !t->saved) {
      pp = &t->next;
      continue;
    }
    /* TRIPWIRE (permanent): a dying task still RUNS on its own stack until
     * its task_switch completes, and that switch is what sets ->saved.
     * Freeing it earlier hands the live stack (and the task struct the
     * switching hart still reads) to the allocator: the next switch then
     * resumes a recycled context, which showed up as "switch to X with sp
     * outside its stack" and as "release of a free lock" under -smp 4. */
    if (!__atomic_load_n(&t->saved, __ATOMIC_ACQUIRE)) {
      pp = &t->next;
      continue;
    }
    *pp = t->next;
    /* no printk here: sched_lock is held and printk can sleep (tx waitq) */
    if (tasks_all == t) {
      tasks_all = t->allnext;
      if (tasks_all_tail == t)
        tasks_all_tail = NULL;
    } else {
      struct task *p = tasks_all;
      while (p->allnext != t)
        p = p->allnext;
      p->allnext = t->allnext;
      if (tasks_all_tail == t)
        tasks_all_tail = p;
    }
    /* the switch log observes task names weakly, so it must not keep this
     * task's name allocation alive either. Detach the entries here, where
     * sched_lock is already held (note_switch writes them under it); the
     * caller releases the weak counts after the lock, because release_weak
     * can free and free takes the buddy lock. */
    sw_log_forget_locked(t, gone, &ngone);
    /* chain onto the freelist via ->next (t is off every list now) */
    t->next = *freelist;
    *freelist = t;
  }
}

/* free reaped tasks; caller must NOT hold sched_lock (buddy lock) */
static void free_tasks(struct task *freelist,
                       moosk::weakref<moosk::string> *gone) MOOSK_NO_TSA;
static void free_tasks(struct task *freelist,
                       moosk::weakref<moosk::string> *gone) {
  while (freelist) {
    struct task *t = freelist;
    freelist = t->next;
    free(t->stack);
    delete t;
  }
  /* Release the switch-log weak counts detached by reap_dead_locked. AFTER
   * the tasks are gone: release_weak can free, and free takes the buddy
   * lock, which must never happen under sched_lock. */
  for (unsigned i = 0; i < 2 * SMP_MAX_CPUS; i++)
    gone[i].release();
}

/* user task first entry: the switch frame sits right below userframe */
static void user_trampoline(struct task *t) {
  (void)t;
  hal::hal_irq_disable(); /* sret/eret re-enables irqs in U-mode */
  hal::user_ret((struct trapframe *)this_cpu()->current->userframe);
  __builtin_unreachable();
}

/* the two user-task variants (spawned process, thread) share everything
 * except the address-space ownership and the entry frame */
struct user_spawn {
  void *aspace;
  bool owns_aspace;
  uintptr_t entry, usp;
  unsigned long a0, a1; /* first-entry argument registers (argc/argv, arg) */
  bool wait;
  const long *dup_fd;
  const struct vfs_file *dup_file;
};

/* link + start a user task (sched_lock held): frame, trampoline, ready */
static void task_start_user_locked(struct task *t, const struct user_spawn *u)
    MOOSK_REQUIRES(sched_lock) {
  task_link_locked(t);
  t->hold = u->wait; /* reaper holds it for sched_wait_task */
  t->aspace = u->aspace;
  t->owns_aspace = u->owns_aspace;
  if (u->dup_fd && u->dup_file)
    for (int i = 0; i < 2; i++) {
      t->dup_fd[i] = u->dup_fd[i];
      t->dup_file[i] = u->dup_file[i];
    }
  t->con = sched_con(); /* inherit the spawning task's console */
  t->fn = user_trampoline;
  t->userframe = t->stack + t->stack_size - STACK_HEADER - TRAPFRAME_SIZE;
  hal::user_tf_init((struct trapframe *)t->userframe, u->entry, u->usp, u->a0,
                    u->a1);
  t->state = T_READY;
  t->sp = task_sp_init(t->userframe, (void *)user_trampoline);
  ready_push_tail(t);
  t->saved = true; /* task_sp_init built a complete context */
}

struct task *task_create_user(moosk::strref name, void *aspace, uintptr_t entry,
                              uintptr_t usp, int argc, uintptr_t argv_va,
                              bool wait, const long *dup_fd,
                              const struct vfs_file *dup_file) {
  /* all allocations OUTSIDE sched_lock (see task_create_base) */
  struct task *t = task_create_base(name, /*kernel=*/false, STACK_SIZE);
  if (!t)
    return NULL;
  struct user_spawn u = {
      .aspace = aspace,
      .owns_aspace = true, /* this task created the tables (elf_run) */
      .entry = entry,
      .usp = usp,
      .a0 = (unsigned long)argc,
      .a1 = (unsigned long)argv_va,
      .wait = wait,
      .dup_fd = dup_fd,
      .dup_file = dup_file,
  };
  hal::hal_irq_disable();
  {
    sched_guard g;
    task_start_user_locked(t, &u);
  }
  hal::hal_irq_enable();
  kick_others();
  return t;
}

/* thread: same as task_create_user but the address space is the
 * creator's (shared, not owned) and the user stack is caller-provided.
 * The entry convention is void fn(uint64_t arg) — arg lands in a0. */
struct task *task_create_thread(moosk::strref name, void *aspace,
                                uintptr_t entry, uintptr_t arg,
                                uintptr_t ustack_top, bool wait) {
  struct task *t = task_create_base(name, /*kernel=*/false, STACK_SIZE);
  if (!t)
    return NULL;
  struct user_spawn u = {
      .aspace = aspace,     /* shared with the creator */
      .owns_aspace = false, /* the creator's task owns the tables */
      .entry = entry,
      .usp = ustack_top & ~15UL,
      .a0 = (unsigned long)arg, /* the entry gets its arg in a0 */
      .a1 = 0,
      .wait = wait,
      .dup_fd = NULL,
      .dup_file = NULL,
  };
  hal::hal_irq_disable();
  {
    sched_guard g;
    task_start_user_locked(t, &u);
  }
  hal::hal_irq_enable();
  kick_others();
  return t;
}

bool sched_aspace_handoff(void *aspace) {
  struct task *cur = sched_current();
  bool handed = false;
  hal::hal_irq_disable();
  {
    sched_guard g;
    for (struct task *t = tasks_all; t; t = t->allnext)
      if (t != cur && t->aspace == aspace && !t->exited) {
        t->owns_aspace = true;
        cur->owns_aspace = false;
        handed = true;
        break;
      }
  }
  hal::hal_irq_enable();
  return handed;
}

/*
 * The task lists are mutated only under sched_lock, but a tick on
 * ANOTHER hart reaps and FREES dead tasks concurrently (ISRs run
 * BKL-free), so walking tasks_all while printing is a use-after-free.
 * The shell commands and the stall dump therefore copy what they print
 * into a bounded snapshot under sched_lock (names copied as strings,
 * not pointers) and print the copy after releasing it. */
#define SNAP_MAX cfg::sched_snap_max
/* name of a snapshot ref, "-" when it holds no task (never allocates) */
static moosk::strarg snap_arg(const moosk::refcnt<moosk::string> &r) {
  return r ? r->arg() : moosk::strarg{"-", 1};
}
struct task_snap {
  moosk::refcnt<moosk::string> name;
  int state;
  const void *wq;
  int saved, bkl;
};
struct sched_snap {
  struct task_snap tasks[SNAP_MAX];
  unsigned ntasks;
  moosk::refcnt<moosk::string> cur[SMP_MAX_CPUS]; /* current task per cpu */
  moosk::refcnt<moosk::string> ready[SNAP_MAX];   /* ready list names */
  unsigned nready;
  unsigned ncpus;
};
static void sched_snapshot(struct sched_snap *s) {
  hal::hal_irq_disable();
  {
    sched_guard g;
    s->ntasks = 0;
    for (struct task *t = tasks_all; t && s->ntasks < SNAP_MAX;
         t = t->allnext) {
      struct task_snap *ts = &s->tasks[s->ntasks++];
      ts->name = t->name;
      ts->state = (int)t->state;
      ts->wq = t->wq;
      ts->saved = t->saved;
      ts->bkl = t->bkl_held;
    }
    s->ncpus = smp_ncpus();
    for (unsigned i = 0; i < s->ncpus && i < SMP_MAX_CPUS; i++)
      s->cur[i] = cpus[i].current ? cpus[i].current->name
                                  : moosk::refcnt<moosk::string>();
    s->nready = 0;
    for (struct task *t = ready; t && s->nready < SNAP_MAX; t = t->next)
      s->ready[s->nready++] = t->name;
  }
  hal::hal_irq_enable();
}

#if MOOSK_DEBUG
/* Stall watchdog: a cpu whose current task stays the SAME non-idle RUNNING
 * task for `sched.stall_ms` in a row is spinning in a leaf with no stack frames
 * to unwind — the failure mode a stack scan cannot see. The dump is DEFERRED
 * to the idle task: the tick must not print (printing takes the console tx
 * lock, which an ISR must not take, and it interleaved lines across harts —
 * the snake-arm64 flake). */
static bool dump_pending; /* dump ready to print */

/* stall threshold in ticks, from the sched.stall_ms runtime knob */
static uint32_t stall_ticks(void) {
  return ((uint32_t)sched_stall_ms + (uint32_t)sched_tick_ms - 1) /
         (uint32_t)sched_tick_ms;
}
#endif

static moosk::strref state_name(enum tstate s);

#if MOOSK_DEBUG
/* full scheduler state, for the stall watchdog. Called from the idle task,
 * which must never WAIT for the console tx lock (it cannot block, see
 * sched_may_block): a busy console leaves the dump pending and the next idle
 * pass retries. Returns true when the dump was emitted. */
static bool sched_dump_state(void) {
  struct sched_snap s;
  sched_snapshot(&s);
  /* ONE print region: a dump emitted as many pr_err calls lets another
   * hart's line land between them, which is exactly the interleaving the
   * tx lock exists to prevent. Format into a buffer, print once. */
  static char buf[1024];
  size_t n = 0;
#define DUMP(...)                                                              \
  do {                                                                         \
    if (n < sizeof(buf))                                                       \
      n += (size_t)moosk_snprintf(buf + n, sizeof(buf) - n, __VA_ARGS__);      \
  } while (0)
  DUMP("E: sched-dump: ready:");
  for (unsigned i = 0; i < s.nready; i++)
    DUMP(" %v", snap_arg(s.ready[i]));
  DUMP("\n");
  for (unsigned i = 0; i < s.ncpus; i++)
    DUMP("sched-dump: cpu %u: current %v\n", i, snap_arg(s.cur[i]));
  for (unsigned i = 0; i < s.ntasks; i++)
    DUMP("sched-dump: task %v: %v wq %p saved %d bkl %d\n",
         s.tasks[i].name->arg(),
         state_name((enum tstate)s.tasks[i].state).arg(), s.tasks[i].wq,
         s.tasks[i].saved, s.tasks[i].bkl);
#undef DUMP
  if (n >= sizeof(buf))
    n = sizeof(buf) - 1; /* dropped: the buffer is a diagnostic, not a log */
  /* never waits for the console: a busy one re-arms the flag */
  return con_puts_if_free(console_boot(), moosk::strref(buf, (unsigned)n));
}
#endif

static void idle(struct task *t) {
  (void)t;
  for (;;) {
#if MOOSK_DEBUG
    /* deferred stall dump (see sched.stall_ms): an idle task is the only
     * context that can print it without sleeping in an ISR, and it must not
     * wait for the console, so a failed try re-arms the flag */
    if (__atomic_exchange_n(&dump_pending, false, __ATOMIC_ACQ_REL) &&
        !sched_dump_state())
      __atomic_store_n(&dump_pending, true, __ATOMIC_RELEASE);
#endif
    /* reaping happens in sched_yield/sched_tick (irqs off): reaping
     * here with irqs on would race the tick's own reap_dead */
    hal::hal_idle(); /* any irq; woken tasks get picked up below */
    sched_yield();
  }
}

void sched_init(void) {
  started = true;
  struct task *t = task_new("idle0", STACK_SIZE); /* alloc OUTSIDE sched_lock */
  hal::hal_irq_disable();
  {
    sched_guard g;
    idle_new(&cpus[0], t);
  }
  hal::hal_irq_enable();
}

/* secondary cpu: per-cpu idle task, then enter the scheduler loop */
void sched_secondary_init(void) {
  per_cpu *pc = this_cpu();
  static char idle_name[SMP_MAX_CPUS][8];
  int n = moosk_snprintf(idle_name[pc->id], 8, "idle%u", pc->id);
  struct task *t =
      task_new(moosk::strref(idle_name[pc->id], (unsigned)n), STACK_SIZE);
  hal::hal_irq_disable();
  {
    sched_guard g;
    idle_new(pc, t);
  }
  hal::hal_irq_enable();
}

static uint64_t tick_delta(void) {
  return (uint64_t)hal::timer_freq() * sched_tick_ms / MSEC_PER_SEC;
}

/* scheduler entry for the boot cpu (main.cc) and secondary cpus
 * (smp.cc); never returns. Same on every cpu: this_cpu() is the boot
 * cpu's &cpus[0] on the boot hart (start.S parks it there). */
void sched_run(void) {
  per_cpu *pc = this_cpu();
  hal::timer_arm(tick_delta());
  hal::timer_irq_enable();
  hal::hal_irq_disable();
  struct task *next;
  {
    sched_guard g;
    next = pick_next_locked();
  }
  if (next->bkl_held)
    bkl_acquire(); /* boot/secondary context never held it */
  /* boot/secondary context retired (prev == NULL: pc->current is still
   * unset before the first switch — pick no longer publishes it); no
   * saved flag to set */
  switch_to("boot", pc, nullptr, next, nullptr);
  __builtin_unreachable();
}

/* False for contexts that must never block on a waitq: the per-cpu
 * boot/secondary context before the first pick (current == NULL) and
 * the idle task. An idle that blocked would be woken onto the SHARED
 * ready list and could then run on another cpu — two harts in one
 * task (this exact bug corrupted task stacks under -smp 4). Such
 * callers must spin on their flag instead (see sleep_lock).
 *
 * The two cases are NOT alike: a hart before its first pick always has
 * its lock holder on another cpu, so spinning on it makes progress,
 * while the idle task can share its cpu with a descheduled holder that
 * only a timer tick — masked by the spin — could run. Anything that
 * would WAIT on behalf of the idle task must use a non-blocking try
 * instead (see sched_current_is_idle and sleep_lock::try_lock). */
bool sched_may_block(void) {
  struct task *cur = this_cpu()->current;
  return cur && cur != this_cpu()->idle;
}

bool sched_current_is_idle(void) {
  const per_cpu *pc = this_cpu();
  /* before sched_init both are NULL, and that is NOT the idle task */
  return pc->idle && pc->current == pc->idle;
}

void sched_wait_until(struct waitq *w, bool (*pred)(void *ctx), void *ctx) {
  per_cpu *pc = this_cpu();
  struct task *prev = pc->current; /* irqs off (caller) */
  /* TRIPWIRE (permanent): blocking needs a current task. The boot
   * context, a secondary hart in bring-up and the per-cpu idle task
   * have none (or must never leave their cpu) — they must spin on
   * their flag instead (see sched_may_block). A NULL current here used
   * to deref through NULL and silently kill the hart. */
  if (!prev)
    panic("sched: wait_until with no current task (cpu %u)\n", pc->id);
  /* TRIPWIRE (permanent): the LIVE stack must belong to pc->current.
   * pc->current is published at the switch point (switch_to), so this
   * holds at every task-context entry; a mismatch here means a switch
   * published without happening — real corruption, panic. */
  sched_check_current("wait_until");
  if (prev->is_idle)
    panic("sched: idle task blocked on waitq %p (cpu %u, caller %p)\n",
          (void *)w, pc->id, __builtin_return_address(0));
  for (;;) {
    {
      sched_guard g;
      /* a fresh enqueue is untimed; a pred that wants a timeout re-arms
       * wake_tick itself (futex with timeout, see sched_futex_wait) */
      prev->wake_tick = 0;
      if (pred(ctx)) {
        /* a wait that completes without blocking is progress: a task that
         * serves input without ever parking (a console flood) is not a
         * stalled leaf spinner, see the stall watchdog */
        prev->run_ticks = 0;
        return; /* irqs still off */
      }
      /* commit: check + enqueue are ONE critical section, so a waker
       * on another hart cannot slip between them (it wakes only what
       * is already on the list). */
      /* TRIPWIRE (permanent): ->next is the waitq link, so a task that is
       * already parked somewhere would splice two queues together. */
      if (prev->wq)
        panic("sched: %v waits on a second waitq (cpu %u, caller %p)\n",
              prev->name->arg(), pc->id, __builtin_return_address(0));
      prev->state = T_WAIT;
      prev->run_ticks = 0; /* blocked = progress, not a stall */
      prev->saved = false; /* ->sp is stale until our own task_switch */
      prev->wq = w;
      prev->next = w->head;
      w->head = prev;
    }
    reschedule();
    /* TRIPWIRE (permanent): a pred that returns true has either not been
     * enqueued or been woken, and every wake unlinks. Still being queued
     * here means a wake path unlinked-and-requeued or the pred ran on a
     * task that is on a waitq — either way the requeue would splice. */
    struct waitq *still;
    {
      sched_guard g;
      still = prev->wq;
    }
    if (still)
      panic("sched: %v left a waitq wait still queued on %p (cpu %u, "
            "caller %p)\n",
            prev->name->arg(), (void *)still, pc->id,
            __builtin_return_address(0));
  }
}

struct timed_wait_ctx {
  bool (*pred)(void *ctx);
  void *ctx;
  struct task *self;
  uint64_t deadline_ms;    /* wall clock; 0 = no timeout */
  uint64_t deadline_ticks; /* tick wake for the above; may fire early under
                            * SMP (ticks++ runs per hart), the pred
                            * re-checks the wall clock and re-arms */
  bool timed_out;
};

/* pred wrapper: re-arm the tick wake every pass (sched_wait_until clears
 * wake_tick on each fresh enqueue and wake_one_locked clears it on an
 * early wake), then let the caller's pred decide */
static bool timed_wait_pred(void *vctx) MOOSK_REQUIRES(sched_lock) {
  struct timed_wait_ctx *c = (struct timed_wait_ctx *)vctx;
  if (c->deadline_ms) {
    c->self->wake_tick = c->deadline_ticks;
    if (time_uptime_ms() >= c->deadline_ms) {
      c->timed_out = true;
      return true;
    }
  }
  return c->pred(c->ctx);
}

bool sched_wait_until_timeout(struct waitq *w, bool (*pred)(void *ctx),
                              void *ctx, uint32_t timeout_ms) {
  /* save/restore, not disable/enable: a caller that already ran with
   * irqs off must not get them re-enabled on return. The mask also makes the
   * current/deadline snapshot sound (a tick must not migrate us in between). */
  uint64_t ie = hal::hal_irq_save();
  struct task *cur = sched_current();
  struct timed_wait_ctx tc = {pred, ctx, cur, 0, 0, false};
  if (timeout_ms) {
    tc.deadline_ms = time_uptime_ms() + timeout_ms;
    tc.deadline_ticks =
        ticks + (timeout_ms + sched_tick_ms - 1) / sched_tick_ms;
  }
  sched_wait_until(w, timed_wait_pred, &tc);
  hal::hal_irq_restore(ie);
  return !tc.timed_out;
}

/* TRIPWIRE (permanent): a spin on a sleep lock in a context that may not
 * block must stay bounded — the holder can only release if it runs, and a
 * spinner with irqs off is never preempted, so an over-long spin is a
 * livelock that burns a hart with no ticks and no output. Reachable only
 * from the idle task and the pre-first-pick context (sched_may_block), so
 * anything this long means the holder cannot progress. */
#define SLEEP_LOCK_SPIN_MAX (1u << 22)

static unsigned waitq_len(struct waitq *w) MOOSK_REQUIRES(sched_lock) {
  unsigned n = 0;
  for (struct task *t = w->head; t; t = t->next)
    n++;
  return n;
}

static void spin_tripwire(struct sleep_lock *l, moosk::strref where) {
  struct task *cur;
  struct task *own;
  unsigned queued;
  {
    sched_guard g;
    cur = sched_current();
    own = l->owner;
    queued = waitq_len(&l->wq);
  }
  panic("%v: unbounded spin on a sleep lock this context may not block on "
        "(holder %v@%p, spinner %v@%p, is_idle %d, waiters %u, depth %u, cpu "
        "%u, at %v, caller %p)\n",
        l->name.arg(), own ? own->name->arg() : moosk::strarg{"none", 4},
        (void *)own, cur ? cur->name->arg() : moosk::strarg{"none", 4},
        (void *)cur, cur ? (int)cur->is_idle : -1, queued, l->depth,
        this_cpu()->id, where.arg(), __builtin_return_address(0));
}

/* pred for sleep_lock::lock: try to take the claim (side effect!) — runs
 * under sched_lock with irqs off, so the claim and the sleep are one
 * critical section and the holder's clear+wake cannot slip between. The
 * owner is recorded in the SAME step as the claim: once busy is ours the
 * owner is already correct, so there is no window where the lock is held
 * but the owner is stale (the tripwires would false-fire on such a
 * window when the new owner is preempted before recording itself). */
static bool sleep_lock_acquire(void *ctx) MOOSK_REQUIRES(sched_lock) {
  struct sleep_lock *l = (struct sleep_lock *)ctx;
  if (__atomic_test_and_set(&l->busy, __ATOMIC_ACQUIRE))
    return false;
  __atomic_store_n(&l->owner, sched_current(), __ATOMIC_RELEASE);
  return true;
}

/* The waiter's own check that the acquire really happened, not just a wake:
 * a spurious wake would leave a task believing it holds the lock. */
static void acquired_tripwire(struct sleep_lock *l, moosk::strref where) {
  struct task *cur;
  struct task *own;
  bool held;
  struct waitq *on;
  {
    sched_guard g;
    cur = sched_current();
    own = l->owner;
    held = l->busy;
    on = cur ? cur->wq : NULL;
  }
  if (held && own == cur && !on)
    return;
  panic("%v: woken without the claim (busy %d, owner %v@%p, waiter %v@%p, "
        "still queued on %p, cpu %u, at %v, caller %p)\n",
        l->name.arg(), (int)held,
        own ? own->name->arg() : moosk::strarg{"none", 4}, (void *)own,
        cur ? cur->name->arg() : moosk::strarg{"none", 4}, (void *)on,
        this_cpu()->id, where.arg(), __builtin_return_address(0));
}

void sleep_lock::lock(moosk::strref where) {
  depth++;
  /* Read current/owner with irqs off: pc->current is published with irqs
   * off at the switch point, so an irqs-on read of this_cpu()->current can
   * straddle a tick that preempts AND migrates this task — the cached
   * per-cpu pointer then names the old cpu's current (false tripwire
   * fires under -smp 4 + load; that was the residual "unlock by non-owner
   * / stale current" panic). */
  uint64_t ie = hal::hal_irq_save();
  /* the owner is recorded from sched_current(), so a stale current would
   * record the WRONG owner and the tripwires would fire on an innocent
   * user. Check at the door. */
  sched_check_current(where);
  struct task *cur = sched_current();
  struct task *prev = __atomic_load_n(&owner, __ATOMIC_ACQUIRE);
  /* TRIPWIRE (permanent): re-acquiring a held lock from the task that
   * already holds it self-deadlocks on the waitq. Panic loudly instead. */
  if (prev && prev == cur) {
    hal::hal_irq_restore(ie);
    panic("%v: recursive lock (task %v, cpu %u, at %v)\n", name.arg(),
          prev->name->arg(), this_cpu()->id, where.arg());
  }
  if (!started) {
    /* boot ctx: single sequential user. owner stays NULL: the per-cpu
     * current task does not exist yet. */
    busy = true;
    hal::hal_irq_restore(ie);
    return;
  }
  if (!sched_may_block()) {
    /* the idle task (and boot-in-sched context) must never block on a
     * waitq: a woken idle lands on the SHARED ready list and may run on
     * another cpu — two harts in one task. The flag is only held for
     * short non-blocking sections, so spinning is bounded. Record the
     * owner right after the claim; the window cannot false-fire the
     * tripwires (busy is held, so no other task can pass them). */
    unsigned spins = 0;
    while (__atomic_test_and_set(&busy, __ATOMIC_ACQUIRE)) {
      if (++spins == SLEEP_LOCK_SPIN_MAX)
        spin_tripwire(this, where);
    }
    __atomic_store_n(&owner, cur, __ATOMIC_RELEASE);
    hal::hal_irq_restore(ie);
    return;
  }
  sched_wait_until(&wq, sleep_lock_acquire, this); /* records owner */
  acquired_tripwire(this, where);
  hal::hal_irq_restore(ie);
}

bool sleep_lock::try_lock(moosk::strref where) {
  /* Non-blocking claim for contexts that may not wait (sched_may_block):
   * such a context retries later instead of burning the hart on a lock a
   * descheduled task holds. Same owner recording as lock(), so a
   * successful try_lock leaves exactly the state lock() would. */
  uint64_t ie = hal::hal_irq_save();
  sched_check_current(where);
  struct task *cur = sched_current();
  struct task *prev = __atomic_load_n(&owner, __ATOMIC_ACQUIRE);
  if (prev && prev == cur) {
    hal::hal_irq_restore(ie);
    panic("%v: recursive try_lock (task %v, cpu %u, at %v)\n", name.arg(),
          prev->name->arg(), this_cpu()->id, where.arg());
  }
  bool got = !__atomic_test_and_set(&busy, __ATOMIC_ACQUIRE);
  if (got) {
    if (started) /* boot ctx keeps the owner NULL, see lock() */
      __atomic_store_n(&owner, cur, __ATOMIC_RELEASE);
    depth++;
  }
  hal::hal_irq_restore(ie);
  return got;
}

void sleep_lock::unlock(moosk::strref where) {
  /* Same irqs-off snapshot as lock(): an irqs-on this_cpu()->current read
   * can straddle a preempt+migrate tick and observe the old cpu's
   * current, false-firing the non-owner tripwire. */
  uint64_t ie = hal::hal_irq_save();
  struct task *cur = sched_current();
  struct task *own = __atomic_load_n(&owner, __ATOMIC_ACQUIRE);
  /* TRIPWIRE (permanent): only the holder may release. A stray unlock
   * clears the flag under the holder's feet, so a second user walks into
   * the middle of its critical section. */
  if (started && own != cur) {
    hal::hal_irq_restore(ie);
    panic("%v: unlock by non-owner (owner %v@%p, current %v@%p, cpu %u, at "
          "%v)\n",
          name.arg(), own ? own->name->arg() : moosk::strarg{"none", 4},
          (void *)own, cur ? cur->name->arg() : moosk::strarg{"none", 4},
          (void *)cur, this_cpu()->id, where.arg());
  }
  depth--;
  if (!started) {
    owner = NULL;
    busy = false;
    hal::hal_irq_restore(ie);
    return;
  }
  /* owner-clear and busy-clear are one release step: a woken acquirer
   * sees busy free only together with owner == NULL, then records itself
   * in the pred — the owner is never stale while the lock is held. */
  __atomic_store_n(&owner, NULL, __ATOMIC_RELEASE);
  __atomic_clear(&busy, __ATOMIC_RELEASE);
  sched_wake_all(&wq);
  hal::hal_irq_restore(ie);
}

/* move one waitq waiter to the ready list (sched_lock held) */
static void wake_one_locked(struct task *t) MOOSK_REQUIRES(sched_lock) {
  /* TRIPWIRE (permanent): only a task parked on a waitq can be woken; any
   * other state means it sits on a second list (->next is the list link) and
   * the wake would corrupt the ready queue. */
  if (t->state != T_WAIT)
    panic("sched: wake of %v in state %d (cpu %u)\n", t->name->arg(),
          (int)t->state, this_cpu()->id);
  t->next = NULL;
  t->wq = NULL;
  t->wake_tick = 0; /* a timed wait that got woken is no longer timed */
  t->state = T_READY;
  if (t->is_idle) /* idles never leave their cpu (see idle_new) */
    panic("sched: idle task woken onto the shared ready list\n");
  ready_push_tail(t);
}

/* sched_wake_all variant for callers already holding sched_lock */
static void wake_locked(struct waitq *w) MOOSK_REQUIRES(sched_lock) {
  struct task *t = w->head;
  w->head = NULL;
  while (t) {
    struct task *n = t->next;
    wake_one_locked(t);
    t = n;
  }
}

/* wake up to n waiters of w (n < 0: all); returns the number woken
 * (sched_lock held) */
static long wake_n_locked(struct waitq *w, long n) MOOSK_REQUIRES(sched_lock) {
  long count = 0;
  struct task **pp = &w->head;
  while (*pp && (n < 0 || count < n)) {
    struct task *t = *pp;
    *pp = t->next;
    wake_one_locked(t);
    count++;
  }
  return count;
}

/* like sched_wake_all but wakes at most n waiters (n < 0: all); returns
 * the number woken */
static long sched_wake_n(struct waitq *w, long n) {
  long rc;
  {
    sched_guard g;
    rc = wake_n_locked(w, n);
  }
  kick_others();
  return rc;
}

void sched_wake_all(struct waitq *w) {
  {
    sched_guard g;
    wake_locked(w);
  }
  kick_others();
}

void sched_wake_pollers(struct vfs_poll_link *links) {
  {
    sched_guard g;
    for (struct vfs_poll_link *l = links; l; l = l->next)
      wake_locked(l->wq);
  }
  kick_others();
}

void sched_sleep_ms(uint32_t ms) {
  uint64_t ie = hal::hal_irq_save();
  per_cpu *pc = this_cpu();
  struct task *prev = pc->current;
  {
    sched_guard g;
    prev->state = T_SLEEP;
    prev->wake_tick = ticks + (ms + sched_tick_ms - 1) / sched_tick_ms;
    prev->next = sleepers;
    prev->saved = false; /* current context not saved yet */
    sleepers = prev;
  }
  reschedule();
  hal::hal_irq_restore(ie);
}

void sched_yield(void) {
  uint64_t ie = hal::hal_irq_save();
  struct task *cur = this_cpu()->current;
  if (cur)
    cur->run_ticks = 0; /* yielding = progress, not a stall */
  struct task *freelist = NULL;
  moosk::weakref<moosk::string> gone[2 * SMP_MAX_CPUS];
  {
    sched_guard g;
    reap_dead_locked(&freelist, gone);
  }
  free_tasks(freelist, gone);
  reschedule();
  hal::hal_irq_restore(ie);
}

/* reschedule IPI: another cpu made a task runnable */
void sched_ipi(void) MOOSK_NO_TSA;
void sched_ipi(void) {
  per_cpu *pc = this_cpu();
  if (!started || !pc->current)
    return;
  if (pc->current == pc->idle && !ready)
    return; /* nothing to do */
  reschedule();
}

void sched_tick(void) {
  hal::timer_arm(tick_delta()); /* one-shot re-arm first, per hart */
  if (!started)
    return;
  per_cpu *pc = this_cpu();
  struct task *prev = pc->current;
  struct task *next = prev;
  struct task *freelist = NULL;
  moosk::weakref<moosk::string> gone[2 * SMP_MAX_CPUS];
  {
    sched_guard g;
    ticks++;
    reap_dead_locked(&freelist, gone);

#if MOOSK_DEBUG
    /* stall watchdog (see sched.stall_ms): a non-idle task that has run
     * that long without yielding or blocking is spinning in
     * a leaf (spinlock::lock, buddy_lock, sched_lock, ...) with no stack
     * frames to unwind — the failure mode a stack scan cannot see.
     * Counting per TASK, not per cpu: a spinning task is preempted
     * every tick, so "same task N ticks in a row on one cpu" never
     * accumulates. run_ticks is cleared on yield/block (progress).
     * Only the flag is set here — the dump must not print from irq
     * context (pr_err takes the console tx lock, which can sleep). */
    if (sched_stall_ms > 0 && prev && prev != pc->idle &&
        ++prev->run_ticks == stall_ticks())
      dump_pending = true;
#endif

    struct task **pp = &sleepers;
    while (*pp) {
      struct task *t = *pp;
      if (ticks >= t->wake_tick) {
        *pp = t->next;
        t->next = NULL;
        t->state = T_READY;
        if (t->is_idle) /* idles never leave their cpu (see idle_new) */
          panic("sched: idle task woken onto the shared ready list\n");
        ready_push_tail(t);
      } else {
        pp = &t->next;
      }
    }

    /* timed waitq waiters (futex with timeout): wake_tick is armed by
     * the wait pred under sched_lock and cleared at every enqueue, so
     * only tasks that explicitly asked for a timeout have it set here.
     * Unlink from the waitq and wake like any other waiter; the pred
     * re-run after the wake reports ETIMEDOUT. */
    for (struct task *t = tasks_all; t; t = t->allnext) {
      if (t->state == T_WAIT && t->wake_tick && ticks >= t->wake_tick) {
        struct waitq *w = t->wq;
        struct task **qq = &w->head;
        while (*qq && *qq != t)
          qq = &(*qq)->next;
        if (*qq) {
          *qq = t->next;
          wake_one_locked(t);
        }
      }
    }

    if (prev) {
      if (prev->state == T_RUNNING && prev != pc->idle) {
        prev->state = T_READY;
        ready_push_tail(prev);
      }
      next = pick_next_locked();
    }
  }
  /* buddy lock: AFTER sched_lock (irqs still off) */
  free_tasks(freelist, gone);
  if (next != prev) {
    if (prev->bkl_held)
      bkl_release();
    if (next->bkl_held)
      bkl_acquire();
    /* the trap epilogue resumes prev later */
    switch_to("tick", pc, prev, next, &prev->saved);
  }
  sched_check_current("tick");
}

/* bkl.held and task->bkl_held are ONE piece of state: the scheduler reads both
 * from interrupt context (tick, resched IPI), so a transition must never be
 * interruptible — an interrupt taken between "lock freed" and "flag cleared"
 * releases the already-free BKL a second time. Hence every hook below masks
 * irqs first. None of them re-enables them: the trap epilogue reprograms
 * ELR/SPSR before its eret and the guest window deliberately runs irqs-off,
 * so the mask is left to the trap return / the next block. */
void bkl_trap_begin(bool from_user, const char *origin) {
  if (!from_user)
    return; /* S-origin: already held, or BKL-free sched/irq code */
  struct task *t = this_cpu()->current;
  if (!t)
    return;
  hal::hal_irq_disable();
  /* TRIPWIRE (permanent): a task entering the kernel from user mode owns no
   * BKL — a set flag here is a leak from an earlier hold (trap_end/switch). */
  if (sched_lock_depths[this_cpu()->id])
    panic("bkl: %s trap from user with sched_lock section %s:%u still open "
          "(cpu %u, task %v, depth %u)\n",
          origin, sched_lock_site(this_cpu()->id),
          sched_lock_line[this_cpu()->id], this_cpu()->id, t->name->arg(),
          sched_lock_depths[this_cpu()->id]);
  if (t->bkl_held)
    panic("bkl: %s trap from user for task %v that still holds the BKL "
          "(cpu %u, trap %u, irq %u, running_on %d, bkl held %u owner_me %d, "
          "prevsw %v->%v at %v, caller %p)\n",
          origin, t->name->arg(), this_cpu()->id, t->trap_depth, t->irq_depth,
          t->running_on, (unsigned)__atomic_load_n(&bkl.held, __ATOMIC_RELAXED),
          (int)(bkl.owner == this_cpu()),
          sw_log[this_cpu()->id].prev.get()
              ? sw_log[this_cpu()->id].prev.get()->arg()
              : moosk::strarg{"-", 1},
          sw_log[this_cpu()->id].next.get()
              ? sw_log[this_cpu()->id].next.get()->arg()
              : moosk::strarg{"-", 1},
          sw_log[this_cpu()->id].where, __builtin_return_address(0));
  bkl_acquire();
  t->bkl_held = true;
}

void bkl_trap_end(bool from_user) {
  if (!from_user)
    return; /* S-origin traps keep whatever their task holds */
  struct task *t = this_cpu()->current;
  if (!t || !t->bkl_held)
    return;
  hal::hal_irq_disable();
  bkl_release();
  t->bkl_held = false; /* back to user mode: BKL-free */
}

/* Guest execution (in-kernel WASM, see sched.hh): drop/re-take the BKL
 * around the guest run. bkl_held=false is exactly the state a user task
 * runs in, so reschedule/task_die/sched_run and the trap hooks already
 * handle it — including a preemption in the middle of the guest run. */
void bkl_guest_begin(void) {
  struct task *t = this_cpu()->current;
  if (!t || !t->bkl_held)
    return;
  hal::hal_irq_disable();
  bkl_release();
  t->bkl_held = false;
}

void bkl_guest_end(void) {
  struct task *t = this_cpu()->current;
  if (!t || t->bkl_held)
    return;
  hal::hal_irq_disable();
  bkl_acquire(); /* spin wait on the BKL: the allowed exception */
  t->bkl_held = true;
}

/* Trap nesting is PER-TASK: sched_tick may preempt a task mid-handler
 * and leave the trap unwound on its stack; other tasks must not see
 * that depth. Boot context has no task, so there is nothing to record. */
void sched_trap_begin(void) {
  struct task *cur = this_cpu()->current;
  if (cur)
    cur->trap_depth++;
}

void sched_trap_end(void) {
  struct task *cur = this_cpu()->current;
  if (cur)
    cur->trap_depth--;
}

bool sched_started(void) { return started; }

/* Which task's stack contains p? (stale-current tripwires; con_putc calls
 * this per emitted byte). The walk MUST run under sched_lock: another
 * hart's tick unlinks AND FREES dead tasks, so a lockless walk is a
 * use-after-free. If this hart already holds the lock (depth > 0), walk
 * directly — re-taking would trip the recursion tripwire. */
struct task *sched_stack_task(const void *p) MOOSK_NO_TSA;
/* the walk itself; sched_lock held (directly or via the caller's section) */
static struct task *stack_task_locked(uintptr_t a) MOOSK_REQUIRES(sched_lock);
static struct task *stack_task_locked(uintptr_t a) {
  for (struct task *t = tasks_all; t; t = t->allnext)
    if (a >= (uintptr_t)t->stack && a < (uintptr_t)t->stack + t->stack_size)
      return t;
  return NULL;
}
struct task *sched_stack_task(const void *p) {
  uintptr_t a = (uintptr_t)p;
  if (sched_lock_held())
    return stack_task_locked(a);
  /* not holding it: become a proper critical section (irqs off, lock
   * held) for the walk; restore the caller's irq state afterwards —
   * con_putc also runs from irq context, where irqs are already off */
  bool irqs = hal::hal_irqs_enabled();
  if (irqs)
    hal::hal_irq_disable();
  struct task *found;
  {
    sched_guard g;
    found = stack_task_locked(a);
  }
  if (irqs)
    hal::hal_irq_enable();
  return found;
}

moosk::strref sched_stack_owner(const void *p) {
  struct task *t = sched_stack_task(p);
  return t ? t->name->ref() : moosk::strref("?", 1);
}

void sched_last_switch(unsigned cpu, moosk::strref *where, moosk::strref *prev,
                       moosk::strref *next, unsigned *seq) {
  struct sw_rec *r = &sw_log[cpu];
  moosk::string *p = r->prev.get();
  moosk::string *n = r->next.get();
  *where = r->where;
  *prev = p ? p->ref() : moosk::strref("-", 1);
  *next = n ? n->ref() : moosk::strref("-", 1);
  *seq = r->seq;
}
struct task *sched_current(void) { return this_cpu()->current; }

void *sched_aspace(void) {
  struct task *cur = this_cpu()->current;
  return cur ? cur->aspace : NULL;
}

/* per-task private context (syscall fs state); NULL until first use */
void *sched_ctx(void) {
  struct task *cur = this_cpu()->current;
  return cur ? cur->ctx : NULL;
}

void sched_set_ctx(void *ctx) {
  struct task *cur = this_cpu()->current;
  if (cur)
    cur->ctx = ctx;
}

/* cwd this task was spawned with: fs_init seeds a fresh context */
moosk::strref sched_init_cwd(void) {
  struct task *cur = this_cpu()->current;
  return (cur && !cur->init_cwd.empty()) ? cur->init_cwd.ref()
                                         : moosk::strref("/", 1);
}

struct console *sched_con(void) {
  struct task *cur = this_cpu()->current;
  return (cur && cur->con) ? cur->con : console_boot();
}

void sched_set_con(struct console *con) {
  struct task *cur = this_cpu()->current;
  if (cur)
    cur->con = con;
}

static moosk::strref state_name(enum tstate s) {
  switch (s) {
  case T_READY:
    return "ready";
  case T_RUNNING:
    return "running";
  case T_WAIT:
    return "wait";
  case T_SLEEP:
    return "sleep";
  case T_DEAD:
    return "dead";
  default:
    return "?";
  }
}

SHELL_CMD("ps", "list tasks",
          [](struct console *con, int, const moosk::strref *) {
            /* snapshot first: another hart's tick can free tasks while we print
             */
            struct sched_snap s;
            sched_snapshot(&s);
            for (unsigned i = 0; i < s.ntasks; i++)
              sh_printf(con, "ps: %v %v\n", s.tasks[i].name->arg(),
                        state_name((enum tstate)s.tasks[i].state).arg());
            return 0;
          });

SHELL_CMD("sched", "dump scheduler state",
          [](struct console *con, int, const moosk::strref *) {
            struct sched_snap s;
            sched_snapshot(&s);
            for (unsigned i = 0; i < s.ncpus; i++)
              sh_printf(con, "sched: cpu %u: current %v\n", i,
                        snap_arg(s.cur[i]));
            for (unsigned i = 0; i < s.ntasks; i++)
              sh_printf(con, "sched: task %v: %v wq %p saved %d bkl %d\n",
                        s.tasks[i].name->arg(),
                        state_name((enum tstate)s.tasks[i].state).arg(),
                        s.tasks[i].wq, s.tasks[i].saved, s.tasks[i].bkl);
            /* one tx region for the whole line: emitting it as one
             * sh_printf per task let another hart's line land inside it */
            {
              moosk::guard<sleep_lock> g(&con->tx);
              sh_printf_locked(con, "sched: ready:");
              for (unsigned i = 0; i < s.nready; i++)
                sh_printf_locked(con, " %v", snap_arg(s.ready[i]));
              sh_printf_locked(con, "\n");
            }
            return 0;
          });

/* BKL wait heuristics: active waiting on the BKL is the one allowed
 * polling exception; these per-cpu counters show how much of it happens
 * (acquisitions, total spins waited, worst single wait). */
SHELL_CMD("bkl", "per-cpu big-kernel-lock wait heuristics",
          [](struct console *con, int, const moosk::strref *) {
            unsigned n = smp_ncpus();
            sh_printf(con, "bkl: cpus %u\n", n);
            for (unsigned i = 0; i < n && i < SMP_MAX_CPUS; i++) {
              struct bkl_stat *st = &bkl_stats[i];
              sh_printf(con,
                        "bkl: cpu %u: acquires %llu spins %llu max-spin %llu\n",
                        i, (unsigned long long)st->acquires,
                        (unsigned long long)st->spins,
                        (unsigned long long)st->max_spins);
            }
            return 0;
          });

SHELL_CMD("sleep", "sleep <ms> (blocks the shell task)",
          [](struct console *, int argc, const moosk::strref *argv) {
            uint32_t ms;
            if (argc < 2 || u32_parse(argv[1], &ms))
              return -1;
            sched_sleep_ms(ms);
            return 0;
          });

/* The stall watchdog only sees a task that burns CPU without yielding, so
 * exercising it needs exactly that; the uptime read keeps the loop alive. */
SHELL_CMD("spin", "busy-wait <ms> without yielding (stall watchdog test)",
          [](struct console *, int argc, const moosk::strref *argv) -> int {
            uint32_t ms;
            if (argc < 2 || u32_parse(argv[1], &ms))
              return -1;
            uint64_t deadline = time_uptime_ms() + ms;
            while (time_uptime_ms() < deadline)
              ;
            return 0;
          });
} /* namespace moos */

/*
 * alloc.hh/moosk.hh declare these at global scope and alloc.cc calls them
 * unqualified from global scope: a definition inside namespace moos would
 * mangle to a DIFFERENT symbol and silently never override the weak no-op
 * (the alloc guard was dead exactly that way until 2026-12-15). */

/* Alloc guard: panics instead of silently deadlocking — allocation/free
 * while a sched_lock section is open on this cpu wedges SMP (lock-order
 * inversion, see sched_lock_depths). panic() itself must not allocate
 * (it emits via con_emit only). The message names the allocating site and
 * the section that holds the lock. No "in irq handler" panic: since
 * spinlock::lock/unlock mask/restore irqs, a buddy holder always runs with
 * irqs off and can never be preempted mid-hold, so irq-context alloc/free
 * can only spin cross-hart on a holder guaranteed to release. */
void moosk_alloc_may_alloc_check(const void *caller) {
  unsigned slot = moos::this_cpu()->id;
  if (slot >= moos::SMP_MAX_CPUS || !moos::sched_lock_depths[slot])
    return;
  struct moos::task *cur = moos::this_cpu()->current;
  struct moos::task *owner = moos::sched_lock_owner[slot];
  moos::panic(
      "alloc: malloc/free under sched_lock (cpu %u, allocator "
      "caller %p, depth %u, section %s:%u opened %llu ticks ago by "
      "%v on cpu %d at sp %p, allocating task %v at sp %p, "
      "lastsw %v->%v at %v)\n",
      slot, caller, moos::sched_lock_depths[slot], moos::sched_lock_site(slot),
      moos::sched_lock_line[slot],
      (unsigned long long)(moos::ticks - moos::sched_lock_opened[slot]),
      owner ? owner->name->arg() : moosk::strarg{"-", 1},
      owner ? owner->running_on : -1, (void *)moos::sched_lock_sp[slot],
      cur ? cur->name->arg() : moosk::strarg{"none", 4},
      (void *)__builtin_frame_address(0),
      moos::sw_log[slot].prev.get() ? moos::sw_log[slot].prev.get()->arg()
                                    : moosk::strarg{"-", 1},
      moos::sw_log[slot].next.get() ? moos::sw_log[slot].next.get()->arg()
                                    : moosk::strarg{"-", 1},
      moos::sw_log[slot].where);
}

/* spinlock tripwire hooks (moosk.hh): owner = this cpu (spinlocks are
 * held with irqs off, so the holder is always on the current hart);
 * violations panic loudly via earlycon. The irq hooks make spinlock::lock
 * mask irqs while held (hal_irq_save/restore). */
const void *moosk_spinlock_owner(void) { return moos::this_cpu(); }
unsigned long moosk_irq_save(void) { return moos::hal::hal_irq_save(); }
void moosk_irq_restore(unsigned long ie) { moos::hal::hal_irq_restore(ie); }
void moosk_cpu_relax(void) { moos::hal::hal_cpu_relax(); }
void moosk_lock_violation(const char *what, const void *lock) {
  const moosk::spinlock *l = (const moosk::spinlock *)lock;
  moos::panic("spinlock %p: %s (cpu %u, held %u, owner %p, caller %p)\n", lock,
              what, moos::this_cpu()->id, (unsigned)l->held, l->owner,
              __builtin_return_address(0));
}
