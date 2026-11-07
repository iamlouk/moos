/* Round-robin scheduler, SMP with one big lock: a single shared ready
 * queue guarded by sched_lock, one idle task PER CPU (idles are never
 * on the ready list; a cpu with an empty queue runs its own idle).
 * All list manipulation happens with irqs disabled under sched_lock;
 * the lock is NOT held across task_switch — every context releases it
 * before switching and re-acquires as needed, so a resumed context
 * never inherits a held lock.
 * All context switches happen with irqs disabled; every task-context
 * resume site re-enables them, trap-context resumes let sret/eret do it.
 */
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
#include "trap.hh"
#include "trapframe.hh"
#include "util.hh"
#include "vfs.hh"
namespace moos {

#define STACK_K 16
#define STACK_SIZE (STACK_K * 1024)
/* buddy header (16 B) stays below the block: usable = STACK_SIZE - 16 */
#define STACK_USABLE (STACK_SIZE - 16)
#define TRAPFRAME_MAX 288 /* biggest arch trapframe + alignment */

static struct task *tasks_all;      /* every live task, creation order */
static struct task *tasks_all_tail; /* append end of tasks_all */
static struct task *dead;  /* exited; memory freed by the next runner */
static struct task *ready; /* runnable, shared by all cpus */
static struct task *sleepers;
/* the big lock: guards ready/sleepers/dead/tasks_all/ticks and the
 * per-cpu current/idle pick. Taken only with irqs disabled. */
static moosk::spinlock sched_lock;
/* PER-CPU depth of open sched_lock sections (only the holder's own hart
 * must see it: another hart legitimately allocates while we hold the
 * lock) — the alloc guard panics if the buddy allocator is entered from
 * inside a section (lock-order inversion: task contexts take the buddy
 * lock with irqs ENABLED, so a tick irq nested on the buddy holder
 * spins on sched_lock forever while the sched_lock holder spins on the
 * buddy lock — the -smp 2/4 wedge). Enforced by
 * moosk_alloc_may_alloc_check below; alloc/free happen BEFORE taking
 * sched_lock, never inside. */
static unsigned sched_lock_depths[SMP_MAX_CPUS];
/* RAII around sched_lock that keeps the depth honest: use this instead
 * of a bare guard<spinlock> everywhere. ASSERTS (permanent, they catch
 * real SMP bugs):
 *  - per-cpu pointer sanity: this_cpu() must resolve through a healthy
 *    tp/sscratch (a U-trap entry with a poisoned sscratch lands here
 *    with tp pointing into the user address space — was the -smp wedge)
 *  - irqs disabled: every sched_lock section is a critical section
 *  - NOT recursive: the lock is not reentrant; nesting a section inside
 *    another one on the same hart deadlocks silently without this */
struct sched_guard {
  moosk::guard<moosk::spinlock> g;
  unsigned slot;
  sched_guard() : g(sched_lock), slot(this_cpu()->id) {
    /* tripwires (permanent; see the panic() note in printk.cc — these
     * CAN fire from inside the lock, so they must not deadlock):
     *  - per-cpu sanity: a corrupt this_cpu() means a trap ran with a
     *    poisoned sscratch/tp (user pointer) — the silent-wedge source
     *  - irqs disabled: every sched_lock section is a critical section
     *  - depth 0: the lock is NOT reentrant; a nested section on the
     *    same hart deadlocks silently (e.g. a waitq pred that blocks) */
    if (slot >= SMP_MAX_CPUS || cpus[slot].id != slot)
      panic("sched: corrupt per-cpu (slot %u, poisoned sscratch/tp?)\n",
            slot);
    if (hal::hal_irqs_enabled())
      panic("sched: sched_lock taken with irqs enabled\n");
    if (sched_lock_depths[slot])
      panic("sched: RECURSIVE sched_lock acquisition (depth %u)\n",
            sched_lock_depths[slot]);
    sched_lock_depths[slot]++;
  }
  ~sched_guard() { sched_lock_depths[slot]--; }
};
/* BIG KERNEL LOCK (SMP stopgap): while more than one cpu is online,
 * only ONE hart executes kernel code at a time; the others must be in
 * user mode or idling. Idle tasks NEVER hold it (they drop it before
 * wfi by construction), user tasks hold it only inside traps, kernel
 * tasks hold it for their whole (running) life. It is dropped and
 * re-taken across every task switch, so blocking while holding it is
 * fine, and it is always the OUTERMOST lock (sched_lock/mm/p9 are only
 * ever taken inside it; ISRs never take it). No-op on single-cpu. */
static moosk::spinlock bkl;
static void bkl_acquire(void) {
  if (smp_ncpus() > 1)
    bkl.lock();
}
static void bkl_release(void) {
  if (smp_ncpus() > 1)
    bkl.unlock();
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
static void wake_locked(struct waitq *w);
long sched_tick_ms = cfg::sched_tick_ms;
static uint64_t ticks;
static bool started;
static void *boot_sp[SMP_MAX_CPUS];

/* arch switch frame build/switch, see arch/$(ARCH)/switch.S.
 * task_switch saves the outgoing context on the outgoing stack while
 * its aspace is still active, THEN switches to the incoming root table,
 * THEN loads the incoming context — the incoming stack may be a user
 * stack mapped only in the incoming aspace. */

/* ---- ready list (call with sched_lock held) ---- */

/* saved is NOT touched here: it marks whether ->sp holds a complete,
 * resumable snapshot (set by task_switch and for fresh tasks; cleared
 * when a context becomes live at pick or at block-commit). A task on
 * the ready list is only PICKED once its saved snapshot exists. */
static void ready_push_tail(struct task *t) {
  t->next = NULL;
  if (!ready) {
    ready = t;
    return;
  }
  struct task *p = ready;
  while (p->next)
    p = p->next;
  p->next = t;
}

/* pick the next task for this cpu: oldest READY task with a saved
 * context, else this cpu's idle. A task whose current context is still
 * live (saved == false: running here, or in-flight between its block
 * commit and its context save) stays on the list: picking it would
 * resume a stale sp on another cpu while it still executes here. Call
 * with sched_lock held; marks the pick running. */
static struct task *pick_next_locked(void) {
  per_cpu *pc = this_cpu();
  struct task **pp = &ready;
  struct task *t = NULL;
  while (*pp) {
    if ((*pp)->saved) {
      t = *pp;
      *pp = t->next;
      t->next = NULL;
      break;
    }
    pp = &(*pp)->next;
  }
  if (!t) {
    t = pc->idle; /* never NULL once the cpu's idle exists */
  }
  /* corruption tripwire: a task with no entry function or no stack must
   * never be picked (a zeroed fn made harts jump to 0) */
  if (!t->fn || !t->stack || !t->name) {
    pr_err("sched: corrupt task %p: name=%p fn=%p stack=%p state=%d sp=%p\n",
           (void *)t, (const void *)t->name, (void *)t->fn.invoke,
           (void *)t->stack, (int)t->state, t->sp);
    panic("sched: corrupt task picked");
  }
  t->state = T_RUNNING;
  t->saved = false; /* the context in ->sp is now live on this cpu */
  pc->current = t;
  pc->kstack_top = t->stack + STACK_USABLE;
  return t;
}

/* ---- task lifecycle ---- */

/* heap-allocate a task with its own stack block; NULL if OOM.
 * NO locks here, and it must stay that way: the buddy allocator lock is
 * taken by task context with irqs ENABLED. Taking it inside a
 * sched_lock critical section inverts against it (a tick irq nested on
 * the buddy holder spins on sched_lock while the reaper under sched_lock
 * spins on buddy_lock — the -smp wedge). Alloc/free BEFORE taking
 * sched_lock, never inside. */
static struct task *task_new(const char *name) {
  struct task *t = (struct task *)calloc(1, sizeof(*t));
  if (!t)
    return NULL;
  t->stack = (uint8_t *)moosk_alloc_aligned(STACK_SIZE - 16, 16); /* one exact block */
  if (!t->stack) {
    free(t);
    return NULL;
  }
  t->name = name;
  return t;
}

/* link a freshly allocated task into the all-tasks list.
 * Call with sched_lock held. */
static void task_link_locked(struct task *t) {
  t->allnext = NULL;
  if (tasks_all_tail)
    tasks_all_tail->allnext = t;
  else
    tasks_all = t;
  tasks_all_tail = t;
}

/* make a fresh task runnable from its trampoline (sched_lock held) */
static void task_start(struct task *t, moosk::fn<void(struct task *)> fn) {
  t->fn = fn;
  t->state = T_READY;
  t->bkl_held = true; /* kernel task: takes the BKL when switched in */
  t->sp = task_sp_init(t->stack + STACK_USABLE, (void *)task_trampoline);
  ready_push_tail(t);
  t->saved = true; /* task_sp_init built a complete context */
}

/* per-cpu idle task: runs when the shared ready queue is empty, so it
 * is NEVER on the ready list. t comes from task_new (allocated OUTSIDE
 * sched_lock, see task_new). sched_lock held. */
static void idle_new(struct per_cpu *pc, struct task *t) {
  if (!t)
    panic("sched: no memory for idle\n");
  task_link_locked(t);
  t->fn = idle;
  t->is_idle = true;
  t->saved = true; /* task_sp_init built a complete context */
  t->state = T_READY;
  t->sp = task_sp_init(t->stack + STACK_USABLE, (void *)task_trampoline);
  pc->idle = t;
}

/* env-like key/value config: fixed table in struct task, inherited from
 * the spawning (current) task. */
int task_env_set(struct task *t, const char *key, const char *val) {
  if (strlen(key) >= TASK_ENV_KEY_MAX)
    return MOOSK_ENAMETOOLONG;
  if (val && strlen(val) >= TASK_ENV_VAL_MAX)
    return MOOSK_ENAMETOOLONG;
  for (unsigned i = 0; i < t->env_n; i++)
    if (!strcmp(t->env[i].key, key)) {
      if (!val) { /* remove: shift the tail down */
        memmove(&t->env[i], &t->env[i + 1], (t->env_n - i - 1) * sizeof(t->env[0]));
        t->env_n--;
        return 0;
      }
      memcpy(t->env[i].val, val, strlen(val) + 1);
      return 0;
    }
  if (!val)
    return MOOSK_ENOENT;
  if (t->env_n >= TASK_ENV_MAX)
    return MOOSK_ENOSPC;
  memcpy(t->env[t->env_n].key, key, strlen(key) + 1);
  memcpy(t->env[t->env_n].val, val, strlen(val) + 1);
  t->env_n++;
  return 0;
}

const char *task_env_get(struct task *t, const char *key) {
  for (unsigned i = 0; i < t->env_n; i++)
    if (!strcmp(t->env[i].key, key))
      return t->env[i].val;
  return NULL;
}

/* copy the current (parent) task's env into a fresh task; no parent (idle
 * at sched_init) = empty env. Call with sched_lock held. */
static void task_env_inherit(struct task *t) {
  struct task *cur = this_cpu()->current;
  if (!cur)
    return;
  memcpy(t->env, cur->env, cur->env_n * sizeof(t->env[0]));
  t->env_n = cur->env_n;
}

/* poke the other online cpus so they re-check the ready list */
static void kick_others(void) {
  unsigned self = this_cpu()->id;
  for (unsigned i = 0; i < smp_ncpus(); i++)
    if (i != self && smp_cpu_online(i))
      hal::mach_ipi_resched(i);
}

int task_create(const char *name, moosk::fn<void(struct task *)> fn) {
  struct task *t = task_new(name); /* alloc OUTSIDE sched_lock */
  if (!t)
    return MOOSK_ENOMEM;
  hal::hal_irq_disable();
  {
    sched_guard g;
    task_link_locked(t);
    task_env_inherit(t);
    task_start(t, fn);
  }
  hal::hal_irq_enable();
  kick_others();
  return 0;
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
    task_switch(&prev->sp, next->sp, hal::aspace_root(next->aspace), pc,
              &prev->saved);
  }
}

/* dead tasks run on their own stacks, so they cannot free themselves:
 * they go on the graveyard list and another cpu's runner reaps them. */
static void task_die(void) {
  per_cpu *pc = this_cpu();
  struct task *prev = pc->current;
  struct task *next;
  {
    sched_guard g;
    prev->state = T_DEAD; /* never resumes */
    prev->exited = true;
    wake_locked(&prev->exit_wq); /* unblock a waiting parent */
    prev->next = dead;
    dead = prev;
    next = pick_next_locked();
  }
  if (prev->bkl_held)
    bkl_release(); /* dying task drops the BKL for good */
  if (next->bkl_held)
    bkl_acquire();
  task_switch(&prev->sp, next->sp, hal::aspace_root(next->aspace), pc,
              &prev->saved);
  __builtin_unreachable();
}

/* current task ends (syscall exit / user fault kill); never resumes */
void sched_task_exit(int code) __attribute__((noreturn));
void sched_task_exit(int code) {
  per_cpu *pc = this_cpu();
  pc->current->exit_code = code;
  hal::hal_irq_disable();
  task_die();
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
static bool exited_pred(void *ctx) {
  struct wait_exit *we = (struct wait_exit *)ctx;
  if (!we->t->exited)
    return false;
  we->code = we->t->exit_code;
  we->t->hold = false; /* reaper may free t from here on */
  return true;
}

int sched_wait_task(struct task *t) {
  struct wait_exit we = {t, 0};
  hal::hal_irq_disable();
  sched_wait_until(&t->exit_wq, exited_pred, &we);
  hal::hal_irq_enable();
  return we.code;
}

/* first entry of a fresh task: current is us */
void task_trampoline(void) {
  hal::hal_irq_enable();
  this_cpu()->current->fn(this_cpu()->current);
  hal::hal_irq_disable();
  task_die();
  __builtin_unreachable();
}

/* unlink exited tasks from the graveyard and all-tasks lists. sched_lock
 * held. Held tasks (a parent still in sched_wait_task) stay. FREED
 * MEMORY IS NOT RELEASED HERE: free() takes the buddy lock, which must
 * never happen under sched_lock (irq-inversion wedge, see task_new) —
 * the caller chains the unlinked tasks onto *freelist and frees them
 * after the lock, still with irqs off. */
static void reap_dead_locked(struct task **freelist) {
  struct task **pp = &dead;
  while (*pp) {
    struct task *t = *pp;
    if (t->hold) { /* zombie: released by the waiter */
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
    /* chain onto the freelist via ->next (t is off every list now) */
    t->next = *freelist;
    *freelist = t;
  }
}

/* free reaped tasks; caller must NOT hold sched_lock (buddy lock) */
static void free_tasks(struct task *freelist) {
  while (freelist) {
    struct task *t = freelist;
    freelist = t->next;
    free(t->stack);
    free(t->init_cwd);
    free(t);
  }
}

/* user task first entry: the switch frame sits right below userframe */
static void user_trampoline(struct task *t) {
  (void)t;
  hal::hal_irq_disable(); /* sret/eret re-enables irqs in U-mode */
  hal::user_ret((struct trapframe *)this_cpu()->current->userframe);
  __builtin_unreachable();
}

struct task *task_create_user(const char *name, void *aspace, uintptr_t entry,
                              uintptr_t usp, int argc,
                              const char *const *argv, bool wait) {
  /* all allocations OUTSIDE sched_lock (see task_new): task, stack, cwd */
  struct task *t = task_new(name);
  if (!t)
    return NULL;
  const char *cwd = task_cwd(); /* inherited cwd, heap copy below */
  t->init_cwd = (char *)calloc(1, VFS_PATH);
  if (!t->init_cwd) {
    free(t->stack);
    free(t);
    return NULL;
  }
  size_t n = strlen(cwd);
  if (n >= VFS_PATH)
    n = VFS_PATH - 1;
  memcpy(t->init_cwd, cwd, n);

  hal::hal_irq_disable();
  {
    sched_guard g;
    task_link_locked(t);
    t->hold = wait; /* reaper holds it for sched_wait_task */
    t->aspace = aspace;
    t->con = sched_con(); /* inherit the spawning shell's console */
    task_env_inherit(t); /* inherit the spawning task's env config */
    t->fn = user_trampoline;
    t->userframe = t->stack + STACK_USABLE - TRAPFRAME_MAX;
    hal::user_tf_init((struct trapframe *)t->userframe, entry, usp, argc,
                      (unsigned long)argv);
    t->state = T_READY;
    t->sp = task_sp_init(t->userframe, (void *)user_trampoline);
    ready_push_tail(t);
    t->saved = true; /* task_sp_init built a complete context */
  }
  hal::hal_irq_enable();
  kick_others();
  return t;
}

static void idle(struct task *t) {
  (void)t;
  for (;;) {
    /* reaping happens in sched_yield/sched_tick (irqs off): reaping
     * here with irqs on would race the tick's own reap_dead */
    hal::hal_idle(); /* any irq; woken tasks get picked up below */
    sched_yield();
  }
}

void sched_init(void) {
  started = true;
  struct task *t = task_new("idle0"); /* alloc OUTSIDE sched_lock */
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
  moosk_snprintf(idle_name[pc->id], 8, "idle%u", pc->id);
  struct task *t = task_new(idle_name[pc->id]); /* OUTSIDE sched_lock */
  hal::hal_irq_disable();
  {
    sched_guard g;
    idle_new(pc, t);
  }
  hal::hal_irq_enable();
}

static const char *state_name(enum tstate s);

static uint64_t tick_delta(void) {
  return (uint64_t)hal::timer_freq() * sched_tick_ms / 1000;
}

#if MOOSK_DEBUG
static unsigned quiescent_ticks; /* watchdog: all-idle ticks in a row */
static bool dump_pending;        /* watchdog dump ready to print */
#endif

void sched_run(void) {
  per_cpu *pc = &cpus[0];
  hal::timer_arm(tick_delta());
  hal::timer_irq_enable();
  hal::hal_irq_disable();
  struct task *next;
  {
    sched_guard g;
    next = pick_next_locked();
  }
  if (next->bkl_held)
    bkl_acquire(); /* boot context never held it */
  task_switch(&boot_sp[pc->id], next->sp, hal::aspace_root(next->aspace),
              pc, nullptr); /* boot context retired */
  __builtin_unreachable();
}

/* per-cpu scheduler entry for secondary cpus (smp.cc); never returns */
void sched_run_cpu(void) {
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
    bkl_acquire();
  task_switch(&boot_sp[pc->id], next->sp, hal::aspace_root(next->aspace),
              pc, nullptr);
  __builtin_unreachable();
}

/* ---- blocking ---- */

/* False for contexts that must never block on a waitq: the per-cpu
 * boot/secondary context before the first pick (current == NULL) and
 * the idle task. An idle that blocked would be woken onto the SHARED
 * ready list and could then run on another cpu — two harts in one
 * task (this exact bug corrupted task stacks under -smp 4). Such
 * callers must spin on their flag instead (see con_tx_lock). */
bool sched_may_block(void) {
  struct task *cur = this_cpu()->current;
  return cur && cur != this_cpu()->idle;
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
  if (prev->is_idle)
    panic("sched: idle task blocked on a waitq (cpu %u)\n", pc->id);
  for (;;) {
    {
      sched_guard g;
      if (pred(ctx))
        return; /* irqs still off */
      /* commit: check + enqueue are ONE critical section, so a waker
       * on another hart cannot slip between them (it wakes only what
       * is already on the list). */
      prev->state = T_WAIT;
      prev->saved = false; /* ->sp is stale until our own task_switch */
      prev->wq = w;
      prev->next = w->head;
      w->head = prev;
    }
    reschedule();
  }
}

/* sched_wake_all variant for callers already holding sched_lock */
static void wake_locked(struct waitq *w) {
  struct task *t = w->head;
  w->head = NULL;
  while (t) {
    struct task *n = t->next;
    t->next = NULL;
    t->wq = NULL;
    t->state = T_READY;
    if (t->is_idle) /* idles never leave their cpu (see idle_new) */
      panic("sched: idle task woken onto the shared ready list\n");
    ready_push_tail(t);
    t = n;
  }
}

void sched_wake_all(struct waitq *w) {
  {
    sched_guard g;
    wake_locked(w);
  }
  kick_others();
}

void sched_sleep_ms(uint32_t ms) {
  hal::hal_irq_disable();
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
  hal::hal_irq_enable();
}

void sched_yield(void) {
  hal::hal_irq_disable();
  struct task *freelist = NULL;
  {
    sched_guard g;
    reap_dead_locked(&freelist);
  }
  free_tasks(freelist);
  reschedule();
  hal::hal_irq_enable();
}

/* reschedule IPI: another cpu made a task runnable */
void sched_ipi(void) {
  per_cpu *pc = this_cpu();
  if (!started || !pc->current)
    return;
  if (pc->current == pc->idle && !ready)
    return; /* nothing to do */
  reschedule();
}

/* ---- tick ---- */

void sched_tick(void) {
  hal::timer_arm(tick_delta()); /* one-shot re-arm first, per hart */
  if (!started)
    return;
  per_cpu *pc = this_cpu();
  struct task *prev = pc->current;
  struct task *next = prev;
  struct task *freelist = NULL;
  {
    sched_guard g;
    ticks++;
    reap_dead_locked(&freelist);

#if MOOSK_DEBUG
    /* quiescence watchdog: dump the full scheduler state every 2s of
     * total idleness. The dump runs AFTER the lock below: pr_err can
     * sleep (putc's waitq path takes sched_lock — dumping under the
     * lock would self-deadlock). */
    if (++quiescent_ticks % 200 == 0)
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

    if (prev) {
      if (prev->state == T_RUNNING && prev != pc->idle) {
        prev->state = T_READY;
        ready_push_tail(prev);
      }
      next = pick_next_locked();
    }
  }
  free_tasks(freelist); /* buddy lock: AFTER sched_lock (irqs still off) */
#if MOOSK_DEBUG
  if (dump_pending) {
    dump_pending = false;
    pr_err("sched-dump: ready:");
    for (struct task *t = ready; t; t = t->next)
      pr_err(" %s(%s)", t->name, t->saved ? "s" : "U");
    pr_err("\n");
    for (unsigned i = 0; i < smp_ncpus(); i++)
      pr_err("sched-dump: cpu %u: current %s\n", i,
             cpus[i].current ? cpus[i].current->name : "-");
    for (struct task *t = tasks_all; t; t = t->allnext)
      pr_err("sched-dump: task %s: %s wq %p saved %d bkl %d\n", t->name,
             state_name(t->state), (void *)t->wq, (int)t->saved,
             (int)t->bkl_held);
  }
#endif
  if (next != prev) {
    if (prev->bkl_held)
      bkl_release();
    if (next->bkl_held)
      bkl_acquire();
    task_switch(&prev->sp, next->sp, /* trap epilogue resumes prev later */
                hal::aspace_root(next->aspace), pc, &prev->saved);
  }
}

/* ---- alloc guard (overrides the weak no-op in lib/moosk/alloc.cc) ----
 * Panics instead of silently deadlocking: allocation/free inside an irq
 * handler, or while a sched_lock section is open anywhere, is a bug that
 * would wedge SMP (see sched_lock_depth). Note panic() itself must not
 * allocate: it emits via con_emit only. */
void moosk_alloc_may_alloc_check(void) {
  if (sched_lock_depths[this_cpu()->id])
    panic("alloc: malloc/free under sched_lock (lock-order inversion)\n");
  if (trap_in_irq())
    panic("alloc: malloc/free inside an irq handler\n");
}

/* ---- big kernel lock: trap entry/exit hooks (see sched.hh) ---- */

void bkl_trap_begin(bool from_user) {
  if (!from_user)
    return; /* S-origin: already held, or BKL-free sched/irq code */
  struct task *t = this_cpu()->current;
  if (t && !t->bkl_held) {
    bkl_acquire();
    t->bkl_held = true;
  }
}

void bkl_trap_end(bool from_user) {
  if (!from_user)
    return; /* S-origin traps keep whatever their task holds */
  struct task *t = this_cpu()->current;
  if (t && t->bkl_held) {
    bkl_release();
    t->bkl_held = false; /* back to user mode: BKL-free */
  }
}

/* ---- introspection ---- */

/* Trap nesting is PER-TASK: sched_tick may preempt a task mid-handler
 * and leave the trap unwound on its stack; other tasks must not see
 * that depth. Boot context (no current task) uses its own counter. */
static uint32_t boot_trap_depth;

void sched_trap_begin(void) {
  struct task *cur = this_cpu()->current;
  if (cur)
    cur->trap_depth++;
  else
    boot_trap_depth++;
}

void sched_trap_end(void) {
  struct task *cur = this_cpu()->current;
  if (cur)
    cur->trap_depth--;
  else
    boot_trap_depth--;
}

bool sched_in_trap(void) {
  struct task *cur = this_cpu()->current;
  return cur ? cur->trap_depth != 0 : boot_trap_depth != 0;
}
bool sched_started(void) { return started; }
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
const char *sched_init_cwd(void) {
  struct task *cur = this_cpu()->current;
  return (cur && cur->init_cwd) ? cur->init_cwd : "/";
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

static const char *state_name(enum tstate s) {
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

static int cmd_ps(struct console *con, int argc, const char *const *argv) {
  (void)argc;
  (void)argv;
  /* lock-free by design: only ever prints, names are static strings */
  for (struct task *t = tasks_all; t; t = t->allnext)
    sh_printf(con, "ps: %s %s\n", t->name, state_name(t->state));
  return 0;
}
SHELL_CMD("ps", "list tasks", cmd_ps);

static int cmd_sched(struct console *con, int argc, const char *const *argv) {
  (void)argc;
  (void)argv;
  for (unsigned i = 0; i < smp_ncpus(); i++) {
    struct task *cur = cpus[i].current;
    sh_printf(con, "sched: cpu %u: current %s idle %s\n", i,
              cur ? cur->name : "-", cpus[i].idle ? cpus[i].idle->name : "-");
  }
  for (struct task *t = tasks_all; t; t = t->allnext)
    sh_printf(con, "sched: task %s: %s wq %p saved %d bkl %d\n", t->name,
              state_name(t->state), (void *)t->wq, (int)t->saved,
              (int)t->bkl_held);
  sh_printf(con, "sched: ready:");
  for (struct task *t = ready; t; t = t->next)
    sh_printf(con, " %s", t->name);
  sh_printf(con, "\n");
  return 0;
}
SHELL_CMD("sched", "dump scheduler state", cmd_sched);

static int cmd_sleep(struct console *con, int argc, const char *const *argv) {
  (void)con;
  uint32_t ms;
  if (argc < 2 || u32_parse(argv[1], &ms))
    return -1;
  sched_sleep_ms(ms);
  return 0;
}
SHELL_CMD("sleep", "sleep <ms> (blocks the shell task)", cmd_sleep);
} /* namespace moos */
