/* Minimal preemptive round-robin scheduler: static task pool, kernel
 * tasks, wait queues, tick-based preemption. */
#ifndef SCHED_H
#define SCHED_H

#include <stdbool.h>
#include <stdint.h>

struct task;

/* Block queue: tasks sleeping on an event (uart rx, virtio, ...).
 * Zero-initialized = empty. */
struct waitq {
  struct task *head;
};

void sched_init(void);
int task_create(const char *name, void (*fn)(void *), void *arg);
void sched_run(void) __attribute__((noreturn));

/* Block current task on w. Call with irqs disabled; returns with irqs
 * still disabled once woken (caller re-checks its condition). */
void sched_wait(struct waitq *w);
/* Block current task for ~ms milliseconds. */
void sched_sleep_ms(uint32_t ms);
/* Cooperative round-robin rotation. */
void sched_yield(void);
/* Timer irq entry (called from arch trap glue). */
void sched_tick(void);

/* Wake all tasks blocked on w. Call from irq context or with irqs off. */
void sched_wake_all(struct waitq *w);

/* Trap nesting, so drivers can poll instead of sleep inside irqs. */
void sched_trap_begin(void);
void sched_trap_end(void);
bool sched_in_trap(void);
bool sched_started(void);
struct task *sched_current(void);

#endif /* SCHED_H */
