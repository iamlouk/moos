/* Minimal preemptive round-robin scheduler: heap-allocated tasks, kernel
 * tasks, wait queues, tick-based preemption. */
#ifndef SCHED_H
#define SCHED_H

#include <stdbool.h>
#include <stdint.h>

#include "moosk/attrs.h"
#include "vfs.h"
#ifdef __cplusplus
namespace moos {

struct console; /* fwd: console.h includes us */
struct task;

/* Interactive console of the current task (its shell), for sh_printf. */
struct console *sched_con(void);
void sched_set_con(struct console *con);

/* Block queue: tasks sleeping on an event (uart rx, virtio, ...).
 * Zero-initialized = empty. */
struct waitq {
  struct task *head;
};

enum tstate {
  T_READY,
  T_RUNNING,
  T_WAIT,
  T_SLEEP,
  T_DEAD, /* on the graveyard list, reaped by the next runner */
};

/* A task: kernel task (fn) or user task (aspace + userframe). */
struct task {
  const char *name;
  void (*fn)(struct task *t, void *arg);
  void *arg;
  void *sp; /* saved stack pointer, arch switch frame */
  uint64_t wake_tick;
  uint32_t trap_depth; /* traps pending in THIS task's context */
  struct console *con; /* interactive console (shell tasks) */
  void *aspace;        /* user page tables; NULL = kernel map */
  void *userframe;     /* first-entry trapframe (user tasks) */
  void *ctx;           /* per-task private data (syscall fs ctx) */
  char *init_cwd;      /* heap cwd inherited by spawned user tasks */
  uint8_t *stack;      /* heap block of STACK_SIZE */
  enum tstate state;
  struct waitq exit_wq; /* parent blocked in sched_wait_task */
  int exit_code;
  bool hold;   /* reaper keeps the struct until it is waited on */
  bool exited; /* ran task_die; exit_wq has been kicked */
  struct waitq *wq;     /* set while T_WAIT */
  struct task *next;    /* ready / wq / sleeper / dead list link */
  struct task *allnext; /* all-tasks list link */
};

void sched_init(void);
int task_create(const char *name, void (*fn)(struct task *t, void *arg),
                void *arg) MOOSK_NONNULL(2);
struct task *task_create_user(const char *name, void *aspace, uintptr_t entry,
                              uintptr_t usp, int argc,
                              const char *const *argv, bool wait);
void sched_task_exit(int code) __attribute__((noreturn));
/* block until t exits (foreground children); returns t's exit code */
int sched_wait_task(struct task *t) MOOSK_NONNULL(1);
void sched_run(void) __attribute__((noreturn));

/* Block current task on w. Call with irqs disabled; returns with irqs
 * still disabled once woken (caller re-checks its condition). */
void sched_wait(struct waitq *w) MOOSK_NONNULL(1);
/* Block current task for ~ms milliseconds. */
void sched_sleep_ms(uint32_t ms);
/* Cooperative round-robin rotation. */
void sched_yield(void);
/* Timer irq entry (called from arch trap glue). */
void sched_tick(void);

/* Wake all tasks blocked on w. Call from irq context or with irqs off. */
void sched_wake_all(struct waitq *w) MOOSK_NONNULL(1);

/* Trap nesting, so drivers can poll instead of sleep inside irqs. */
void sched_trap_begin(void);
void sched_trap_end(void);
bool sched_in_trap(void);
bool sched_started(void);
struct task *sched_current(void);
void *sched_aspace(void); /* current task's user tables, NULL = kernel */
void *sched_ctx(void);    /* per-task private context (syscall fs) */
void sched_set_ctx(void *ctx);
const char *sched_init_cwd(void); /* cwd this task was spawned with */

} /* namespace moos */
#endif

#endif /* SCHED_H */
