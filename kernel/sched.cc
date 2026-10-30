/* Round-robin scheduler. One cpu for now; idle is a real task (kept last
 * in the ready list) so SMP can later give each cpu its own idle task.
 * All context switches happen with irqs disabled; every task-context
 * resume site re-enables them, trap-context resumes let sret/eret do it.
 */
#include <stdint.h>

#include "config.hh"
#include "console.hh"
#include "hal.hh"
#include "moosk/moosk.hh"
#include "moosk/alloc.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "syscall.hh"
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
static struct task *ready; /* runnable, idle always last */
static struct task *sleepers;
static struct task *current_task; /* TODO(SMP): per-cpu */
static struct task *idle_task;    /* TODO(SMP): one per cpu */
/* asm-visible: kernel stack top of current_task. rv64 trap entry swaps
 * task_switch and task_sp_init are defined in arch/$(ARCH)/switch.S */
extern "C" void *task_sp_init(void *stack_top, void *entry);
extern "C" void task_switch(void **old_sp, void *new_sp, uintptr_t new_root,
                 void *new_kstack_top);

static void task_trampoline(void);
/* asm-visible: kernel stack top of current_task. rv64 trap entry swaps
 * it against sscratch so U-mode traps run on the kernel stack; the
 * sret paths and every task_switch re-arm it. */
extern "C" { void *sched_kstack_top; } /* asm-visible, switch.S/trap_entry.S */
long sched_tick_ms = cfg::sched_tick_ms;
static uint64_t ticks;
static bool started;
static void *boot_sp;

/* arch switch frame build/switch, see arch/$(ARCH)/switch.S.
 * task_switch saves the outgoing context on the outgoing stack while
 * its aspace is still active, THEN switches to the incoming root table,
 * THEN loads the incoming context — the incoming stack may be a user
 * stack mapped only in the incoming aspace. */

/* ---- ready list ---- */

/* append after real tasks, before idle */
static void ready_push_tail(struct task *t) {
  t->next = NULL;
  if (!ready || ready == idle_task) {
    t->next = ready;
    ready = t;
    return;
  }
  struct task *p = ready;
  while (p->next && p->next != idle_task)
    p = p->next;
  t->next = p->next;
  p->next = t;
}

static struct task *ready_pop_head(void) {
  struct task *t = ready;
  ready = t->next;
  t->next = NULL;
  return t;
}

/* ---- task lifecycle ---- */

/* heap-allocated task with its own stack block; NULL if OOM */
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
  t->allnext = NULL;
  if (tasks_all_tail)
    tasks_all_tail->allnext = t;
  else
    tasks_all = t;
  tasks_all_tail = t;
  return t;
}

/* make a fresh task runnable from its trampoline */
static void task_start(struct task *t, moosk::fn<void(struct task *)> fn) {
  t->fn = fn;
  t->state = T_READY;
  t->sp = task_sp_init(t->stack + STACK_USABLE, (void *)task_trampoline);
  ready_push_tail(t);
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
 * at sched_init) = empty env */
static void task_env_inherit(struct task *t) {
  if (!current_task)
    return;
  memcpy(t->env, current_task->env, current_task->env_n * sizeof(t->env[0]));
  t->env_n = current_task->env_n;
}

int task_create(const char *name, moosk::fn<void(struct task *)> fn) {
  struct task *t = task_new(name);
  if (!t)
    return MOOSK_ENOMEM;
  task_env_inherit(t);
  task_start(t, fn);
  return 0;
}

/* irqs must be off; never returns for dying tasks */
static void switch_away(void) {
  struct task *prev = current_task;
  struct task *next = ready_pop_head(); /* idle keeps this non-NULL */
  pr_dbg("switch_away: %s -> %s (sp=%p ksp=%p)\n", prev->name, next->name,
         next->sp, (void *)(next->stack + STACK_USABLE));
  current_task = next;
  next->state = T_RUNNING;
  sched_kstack_top = next->stack + STACK_USABLE;
  task_switch(&prev->sp, next->sp, hal::aspace_root(next->aspace),
              sched_kstack_top);
  /* back in prev; whoever switched into us set current_task = prev */
}

/* dead tasks run on their own stacks, so they cannot free themselves:
 * they go on the graveyard list and the next runner reaps them. */
static void task_die(void) {
  pr_dbg("task_die: %s sp=%p\n", current_task->name, current_task->sp);
  current_task->state = T_DEAD; /* never resumes */
  current_task->exited = true;
  sched_wake_all(&current_task->exit_wq); /* unblock a waiting parent */
  current_task->next = dead;
  dead = current_task;
  switch_away();
}

/* current task ends (syscall exit / user fault kill); never resumes */
void sched_task_exit(int code) __attribute__((noreturn));
void sched_task_exit(int code) {
  current_task->exit_code = code;
  hal::hal_irq_disable();
  task_die();
  __builtin_unreachable();
}

/* block the current task until t exits; returns t's exit code. Only
 * the spawner may call this, exactly once. */
int sched_wait_task(struct task *t) {
  hal::hal_irq_disable();
  while (!t->exited)
    sched_wait(&t->exit_wq);
  int code = t->exit_code;
  t->hold = false; /* reaper may free t from here on */
  hal::hal_irq_enable();
  return code;
}

/* first entry of a fresh task: current_task is us */
void task_trampoline(void) {
  hal::hal_irq_enable();
  current_task->fn(current_task);
  hal::hal_irq_disable();
  task_die();
  __builtin_unreachable();
}

/* free graveyard memory; must run in ANOTHER task's context. Held
 * tasks (a parent still in sched_wait_task) stay until unheld. */
static void reap_dead(void) {
  struct task **pp = &dead;
  while (*pp) {
    struct task *t = *pp;
    if (t->hold) { /* zombie: released by the waiter */
      pp = &t->next;
      continue;
    }
    *pp = t->next;
    t->next = NULL;
    pr_dbg("reap: %s\n", t->name);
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
    free(t->stack);
    free(t->init_cwd);
    free(t);
  }
}

/* user task first entry: the switch frame sits right below userframe */
static void user_trampoline(struct task *t) {
  (void)t;
  hal::hal_irq_disable(); /* sret/eret re-enables irqs in U-mode */
  hal::user_ret((struct trapframe *)current_task->userframe);
  __builtin_unreachable();
}

struct task *task_create_user(const char *name, void *aspace, uintptr_t entry,
                              uintptr_t usp, int argc,
                              const char *const *argv, bool wait) {
  struct task *t = task_new(name);
  if (!t)
    return NULL;
  t->hold = wait; /* reaper holds it for sched_wait_task */
  t->aspace = aspace;
  t->con = sched_con(); /* inherit the spawning shell's console */
  task_env_inherit(t); /* inherit the spawning task's env config */
  /* the spawned task inherits the spawning task's cwd (unix style) */
  const char *cwd = task_cwd();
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
  t->fn = user_trampoline;
  t->userframe = t->stack + STACK_USABLE - TRAPFRAME_MAX;
  hal::user_tf_init((struct trapframe *)t->userframe, entry, usp, argc, (unsigned long)argv);
  t->state = T_READY;
  t->sp = task_sp_init(t->userframe, (void *)user_trampoline);
  ready_push_tail(t);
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
  idle_task = task_new("idle0");
  if (!idle_task)
    panic("sched: no memory for idle\n");
  task_start(idle_task, idle);
}

static uint64_t tick_delta(void) {
  return (uint64_t)hal::timer_freq() * sched_tick_ms / 1000;
}

void sched_run(void) {
  started = true;
  hal::timer_arm(tick_delta());
  hal::timer_irq_enable();
  hal::hal_irq_disable();
  current_task = ready_pop_head();
  current_task->state = T_RUNNING;
  sched_kstack_top = current_task->stack + STACK_USABLE;
  task_switch(&boot_sp, current_task->sp,
              hal::aspace_root(current_task->aspace),
              sched_kstack_top); /* boot context retired */
  __builtin_unreachable();
}

/* ---- blocking ---- */

void sched_wait(struct waitq *w) {
  struct task *prev = current_task; /* irqs off (caller) */
  prev->state = T_WAIT;
  prev->wq = w;
  prev->next = w->head;
  w->head = prev;
  switch_away();
}

void sched_wake_all(struct waitq *w) {
  struct task *t = w->head;
  w->head = NULL;
  while (t) {
    struct task *n = t->next;
    t->next = NULL;
    t->wq = NULL;
    t->state = T_READY;
    ready_push_tail(t);
    t = n;
  }
}

void sched_sleep_ms(uint32_t ms) {
  hal::hal_irq_disable();
  struct task *prev = current_task;
  prev->state = T_SLEEP;
  prev->wake_tick = ticks + (ms + sched_tick_ms - 1) / sched_tick_ms;
  prev->next = sleepers;
  sleepers = prev;
  switch_away();
  hal::hal_irq_enable();
}

void sched_yield(void) {
  hal::hal_irq_disable();
  reap_dead();
  struct task *prev = current_task;
  prev->state = T_READY;
  ready_push_tail(prev);
  struct task *next = ready_pop_head();
  if (next != prev) {
    current_task = next;
    next->state = T_RUNNING;
    sched_kstack_top = next->stack + STACK_USABLE;
    task_switch(&prev->sp, next->sp, hal::aspace_root(next->aspace),
                sched_kstack_top);
  } else {
    current_task = prev;
    prev->state = T_RUNNING;
  }
  hal::hal_irq_enable();
}

/* ---- tick ---- */

void sched_tick(void) {
  ticks++;
  hal::timer_arm(tick_delta()); /* one-shot re-arm first */
  reap_dead();

  struct task **pp = &sleepers;
  while (*pp) {
    struct task *t = *pp;
    if (ticks >= t->wake_tick) {
      *pp = t->next;
      t->next = NULL;
      t->state = T_READY;
      ready_push_tail(t);
    } else {
      pp = &t->next;
    }
  }

  if (!started || !current_task)
    return;
  struct task *prev = current_task;
  prev->state = T_READY;
  ready_push_tail(prev);
  struct task *next = ready_pop_head();
  if (next == prev) {
    prev->state = T_RUNNING;
    return;
  }
  current_task = next;
  next->state = T_RUNNING;
  sched_kstack_top = next->stack + STACK_USABLE;
  task_switch(&prev->sp, next->sp, /* trap epilogue resumes prev later */
              hal::aspace_root(next->aspace), sched_kstack_top);
}

/* ---- introspection ---- */

/* Trap nesting is PER-TASK: sched_tick may preempt a task mid-handler
 * and leave the trap unwound on its stack; other tasks must not see
 * that depth. Boot context (no current task) uses its own counter. */
static uint32_t boot_trap_depth;

void sched_trap_begin(void) {
  if (current_task)
    current_task->trap_depth++;
  else
    boot_trap_depth++;
}

void sched_trap_end(void) {
  if (current_task)
    current_task->trap_depth--;
  else
    boot_trap_depth--;
}

bool sched_in_trap(void) {
  return current_task ? current_task->trap_depth != 0 : boot_trap_depth != 0;
}
bool sched_started(void) { return started; }
struct task *sched_current(void) { return current_task; }

void *sched_aspace(void) { return current_task ? current_task->aspace : NULL; }

/* per-task private context (syscall fs state); NULL until first use */
void *sched_ctx(void) { return current_task ? current_task->ctx : NULL; }

void sched_set_ctx(void *ctx) {
  if (current_task)
    current_task->ctx = ctx;
}

/* cwd this task was spawned with: fs_init seeds a fresh context */
const char *sched_init_cwd(void) {
  return (current_task && current_task->init_cwd) ? current_task->init_cwd
                                                  : "/";
}

struct console *sched_con(void) {
  return (current_task && current_task->con) ? current_task->con
                                             : console_boot();
}

void sched_set_con(struct console *con) {
  if (current_task)
    current_task->con = con;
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
  for (struct task *t = tasks_all; t; t = t->allnext)
    sh_printf(con, "ps: %s %s\n", t->name, state_name(t->state));
  return 0;
}
SHELL_CMD("ps", "list tasks", cmd_ps);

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
