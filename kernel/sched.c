/* Round-robin scheduler. One cpu for now; idle is a real task (kept last
 * in the ready list) so SMP can later give each cpu its own idle task.
 * All context switches happen with irqs disabled; every task-context
 * resume site re-enables them, trap-context resumes let sret/eret do it.
 */
#include <stdint.h>

#include "hal.h"
#include "mach.h"
#include "printk.h"
#include "sched.h"
#include "shell.h"
#include "util.h"

#define NTASKS 8
#define STACK_K 16
#define TICK_MS 10

enum tstate {
  T_FREE,
  T_READY,
  T_RUNNING,
  T_WAIT,
  T_SLEEP,
  T_DEAD,
};

struct task {
  const char *name;
  void (*fn)(void *);
  void *arg;
  void *sp; /* saved stack pointer, arch switch frame */
  uint64_t wake_tick;
  uint32_t trap_depth; /* traps pending in THIS task's context */
  enum tstate state;
  struct waitq *wq;  /* set while T_WAIT */
  struct task *next; /* ready / wq / sleeper list link */
  uint8_t stack[STACK_K * 1024] __attribute__((aligned(16)));
};

static struct task tasks[NTASKS];
static struct task *ready; /* runnable, idle always last */
static struct task *sleepers;
static struct task *current_task; /* TODO(SMP): per-cpu */
static struct task *idle_task;    /* TODO(SMP): one per cpu */
static uint64_t ticks;
static bool started;
static void *boot_sp;

/* arch switch frame build/switch, see arch/$(ARCH)/switch.S */
void *task_sp_init(void *stack_top, void *entry);
void task_switch(void **old_sp, void *new_sp);
void task_trampoline(void);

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

int task_create(const char *name, void (*fn)(void *), void *arg) {
  for (struct task *t = tasks; t < tasks + NTASKS; t++) {
    if (t->state != T_FREE && t->state != T_DEAD)
      continue;
    t->name = name;
    t->fn = fn;
    t->arg = arg;
    t->wq = NULL;
    t->wake_tick = 0;
    t->state = T_READY;
    t->sp = task_sp_init(t->stack + sizeof(t->stack), task_trampoline);
    ready_push_tail(t);
    return 0;
  }
  return -1;
}

/* irqs must be off; never returns for dying tasks */
static void switch_away(void) {
  struct task *prev = current_task;
  struct task *next = ready_pop_head(); /* idle keeps this non-NULL */
  current_task = next;
  next->state = T_RUNNING;
  task_switch(&prev->sp, next->sp);
  /* back in prev; whoever switched into us set current_task = prev */
}

/* first entry of a fresh task: current_task is us */
void task_trampoline(void) {
  hal_irq_enable();
  current_task->fn(current_task->arg);
  hal_irq_disable();
  current_task->state = T_DEAD; /* slot reusable, we never resume */
  switch_away();
  __builtin_unreachable();
}

static void idle(void *arg) {
  (void)arg;
  for (;;) {
    hal_idle(); /* any irq; woken tasks get picked up below */
    sched_yield();
  }
}

void sched_init(void) {
  if (task_create("idle0", idle, NULL))
    panic("sched: no task slot for idle\n");
  idle_task = &tasks[0];
}

static uint64_t tick_delta(void) {
  return (uint64_t)mach_timer_freq() * TICK_MS / 1000;
}

void sched_run(void) {
  started = true;
  mach_timer_arm(tick_delta());
  mach_timer_irq_enable();
  hal_irq_disable();
  current_task = ready_pop_head();
  current_task->state = T_RUNNING;
  task_switch(&boot_sp, current_task->sp); /* boot context retired */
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
  hal_irq_disable();
  struct task *prev = current_task;
  prev->state = T_SLEEP;
  prev->wake_tick = ticks + (ms + TICK_MS - 1) / TICK_MS;
  prev->next = sleepers;
  sleepers = prev;
  switch_away();
  hal_irq_enable();
}

void sched_yield(void) {
  hal_irq_disable();
  struct task *prev = current_task;
  prev->state = T_READY;
  ready_push_tail(prev);
  struct task *next = ready_pop_head();
  if (next != prev) {
    current_task = next;
    next->state = T_RUNNING;
    task_switch(&prev->sp, next->sp);
  } else {
    current_task = prev;
    prev->state = T_RUNNING;
  }
  hal_irq_enable();
}

/* ---- tick ---- */

void sched_tick(void) {
  ticks++;
  mach_timer_arm(tick_delta()); /* one-shot re-arm first */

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
  task_switch(&prev->sp, next->sp); /* trap epilogue resumes prev later */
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

static int cmd_ps(int argc, char **argv) {
  (void)argc;
  (void)argv;
  for (struct task *t = tasks; t < tasks + NTASKS; t++)
    if (t->state != T_FREE)
      printk("ps: %s %s\n", t->name, state_name(t->state));
  return 0;
}
SHELL_CMD("ps", "list tasks", cmd_ps);

static int cmd_sleep(int argc, char **argv) {
  uint32_t ms;
  if (argc < 2 || u32_parse(argv[1], &ms))
    return -1;
  sched_sleep_ms(ms);
  return 0;
}
SHELL_CMD("sleep", "sleep <ms> (blocks the shell task)", cmd_sleep);
