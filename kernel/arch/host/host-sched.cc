/* host-sched.cc — the hosted core's single-task "scheduler". The real
 * sched.cc switches contexts in arch asm; in-process on the host there is
 * exactly one running context at a time and the runner drives guest tasks
 * explicitly through the run_task callback, so this file provides the sched
 * symbols the kernel core (syscall.cc, console.cc, elf.cc, ...) links
 * against, over a trivial one-task model:
 *   - sched_current() is a glue-global pointer (host_current)
 *   - waitqs never have sleepers (nothing runs concurrently); the wait
 *     loops pump the host console input instead
 *   - sleep_lock is a plain flag (never contended single-threaded; a
 *     recursive acquire panics like the real tripwire)
 *   - task exit unwinds via longjmp back into host_wait_task */
#include <setjmp.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include "console.hh"
#include "hal.hh"
#include "host-glue.hh"
#include "moosk/alloc.hh"
#include "moosk/printf.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "smp.hh"
#include "syscall.hh"
#include "time.hh"
#include "trap.hh"
#include "util.hh"

namespace moos {

moosk::spinlock sched_lock;

/* ---- current task ---- */
static struct task *g_current;
static struct task *g_init; /* the runner's own context ("init") */

struct task *host_current(void) { return g_current; }
void host_set_current(struct task *t) { g_current = t; }

struct task *sched_current(void) { return g_current; }
struct console *sched_con(void) { return g_current ? g_current->con : NULL; }
void sched_set_con(struct console *con) {
  if (g_current)
    g_current->con = con;
}
void *sched_aspace(void) { return g_current ? g_current->aspace : NULL; }
void *sched_ctx(void) { return g_current ? g_current->ctx : NULL; }
void sched_set_ctx(void *ctx) {
  if (g_current)
    g_current->ctx = ctx;
}
moosk::strref sched_init_cwd(void) {
  return g_current ? g_current->init_cwd.ref() : moosk::strref("/", 1);
}
moosk::strref sched_stack_owner(const void *p) {
  (void)p;
  return g_current ? g_current->name->ref() : moosk::strref();
}
void sched_check_current(moosk::strref where) {
  (void)where;
  if (!g_current)
    panic("host: sched_check_current with no current task\n");
}
bool sched_started(void) { return true; }
void sched_last_switch(unsigned cpu, moosk::strref *where, moosk::strref *prev,
                       moosk::strref *next, unsigned *seq) {
  (void)cpu;
  *where = "host";
  *prev = g_current ? g_current->name->ref() : moosk::strref();
  *next = *prev;
  *seq = 0;
}
struct task *sched_stack_task(const void *p) {
  (void)p;
  return g_current; /* single-threaded: the live stack is the current task's */
}
bool sched_may_block(void) { return true; }
void sched_trap_begin(void) {}
void sched_trap_end(void) {}
void bkl_trap_begin(bool from_user) { (void)from_user; }
void bkl_trap_end(bool from_user) { (void)from_user; }
void bkl_guest_begin(void) {}
void bkl_guest_end(void) {}

/* ---- sleep_lock: single-threaded flag with the recursive-acquire tripwire
 * ---- */
void sleep_lock::lock(moosk::strref where) {
  if (busy)
    panic("host: sleep_lock '%v' recursive acquire at %v\n", name.arg(),
          where.arg());
  busy = true;
  owner = g_current;
}
void sleep_lock::unlock(moosk::strref where) {
  if (!busy || owner != g_current)
    panic("host: sleep_lock '%v' bad unlock at %v\n", name.arg(), where.arg());
  busy = false;
  owner = NULL;
}

/* ---- waitqs: nothing sleeps concurrently; pump host input and re-check ----
 */
void host_console_pump(unsigned timeout_ms); /* host-console.cc */

void sched_wake_all(struct waitq *w) { (void)w; }

void sched_wake_pollers(struct vfs_poll_link *links) { (void)links; }

void sched_wait_until(struct waitq *w, bool (*pred)(void *ctx), void *ctx) {
  (void)w;
  for (;;) {
    if (pred(ctx))
      return;
    host_console_pump(0xffffffffu); /* block until host input arrives */
  }
}
bool sched_wait_until_timeout(struct waitq *w, bool (*pred)(void *ctx),
                              void *ctx, uint32_t timeout_ms) {
  (void)w;
  /* 0 = forever per the sched.hh contract — host_console_pump(0) would be
   * a NON-blocking poll, so a forever-wait would busy-spin the host; map it
   * to the pump's infinite timeout. With a real timeout, loop until the
   * wall-clock deadline: one pump can return early on unrelated input, and
   * giving up then would report a timeout before the budget elapsed. */
  uint64_t deadline = time_uptime_ms() + timeout_ms;
  for (;;) {
    if (pred(ctx))
      return true;
    if (!timeout_ms) {
      host_console_pump(0xffffffffu);
      continue;
    }
    uint64_t now = time_uptime_ms();
    if (now >= deadline)
      return false;
    host_console_pump((unsigned)(deadline - now));
  }
}
void sched_sleep_ms(uint32_t ms) {
  struct timespec ts = {(time_t)(ms / 1000), (long)(ms % 1000) * 1000000l};
  nanosleep(&ts, NULL);
}
void sched_yield(void) {}
void sched_tick(void) {}
void sched_ipi(void) {}
void sched_init(void) {}
void sched_secondary_init(void) {}
void sched_run(void) { __builtin_trap(); }

/* futexes: no concurrency on the host, so a wait with a matching value is
 * immediately "woken" and a mismatch is EAGAIN, exactly the syscall contract */
long sched_futex_wait(volatile uint32_t *word, uint32_t expected,
                      uint32_t timeout_ms) {
  (void)timeout_ms;
  return *word == expected ? 0 : MOOSK_EAGAIN;
}
long sched_futex_wake(void *aspace, uintptr_t addr, long n) {
  (void)aspace;
  (void)addr;
  (void)n;
  /* no waiter can exist single-threaded (a matching futex_wait returns
   * immediately), so the truthful woken count is 0 — the kernel returns
   * the real count, guests must not see n claimed woken */
  return 0;
}

/* ---- env-like per-task key/value namespace ---- */
int task_env_set(struct task *t, moosk::strref key, moosk::strref val) {
  if (!t)
    return MOOSK_EINVAL;
  for (unsigned i = 0; i < t->env.size(); i++) {
    if (t->env[i].key.ref() == key) {
      if (val.empty()) { /* remove */
        t->env[i] = t->env[t->env.size() - 1];
        t->env.pop();
        return 0;
      }
      t->env[i].val = moosk::string(val);
      return 0;
    }
  }
  if (val.empty())
    return MOOSK_ENOENT;
  t->env.push(task_env{moosk::string(key), moosk::string(val)});
  return 0;
}
moosk::strref task_env_get(struct task *t, moosk::strref key) {
  if (!t)
    return moosk::strref();
  for (unsigned i = 0; i < t->env.size(); i++)
    if (t->env[i].key.ref() == key)
      return t->env[i].val.ref();
  return moosk::strref();
}

/* ---- task lifecycle: the runner drives guests via the run_task callback ----
 */
static uint64_t next_task_id = 1;
static struct task *task_list; /* all live/held tasks, glue-owned list */

static host_run_task_fn run_task_fn;
static void *run_task_arg;
void host_set_run_task(host_run_task_fn fn, void *arg) {
  run_task_fn = fn;
  run_task_arg = arg;
}

/* exit unwind stack: guests may spawn guests (SYS_SPAWN inside a guest),
 * so each host_wait_task pushes its own jmp_buf */
#define EXIT_JMP_MAX 8
static jmp_buf exit_jmp[EXIT_JMP_MAX];
static unsigned exit_jmp_depth;
static int exit_code;
static bool in_guest;

void host_task_exit(int code) {
  if (!in_guest || !exit_jmp_depth)
    panic("host: task exit outside a guest run\n");
  /* Host twin of the kernel task_die hook (992aa94): destroy the per-task
   * fs ctx on EVERY exit path before unwinding. task_do_exit already did
   * this (and cleared ctx) on the SYS_EXIT path, but a guest that simply
   * returns from its entry must not leak its ctx either; idempotent. */
  if (void *ctx = sched_ctx()) {
    sys_task_ctx_destroy(ctx);
    sched_set_ctx(NULL);
  }
  exit_code = code;
  in_guest = false;
  longjmp(exit_jmp[exit_jmp_depth - 1], 1);
}
void sched_task_exit(int code) { host_task_exit(code); }

long host_wait_task(uint64_t id) {
  struct task *t = NULL;
  for (struct task *p = task_list; p; p = p->allnext)
    if (p->id == id)
      t = p;
  if (!t)
    return MOOSK_ENOENT;
  if (!run_task_fn)
    return MOOSK_ENOSYS;
  struct trapframe *tf = (struct trapframe *)t->userframe;
  struct task *prev = g_current;
  bool prev_in_guest = in_guest;
  g_current = t;
  in_guest = true;
  if (exit_jmp_depth >= EXIT_JMP_MAX)
    panic("host: guest nesting too deep\n");
  if (setjmp(exit_jmp[exit_jmp_depth++]) == 0) {
    run_task_fn(tf->entry, tf->argc, tf->argv, run_task_arg);
    /* guest returned without exit: treat as exit 0 */
    host_task_exit(0);
  }
  exit_jmp_depth--;
  g_current = prev;
  in_guest = prev_in_guest; /* a nested wait must not clear the parent's */
  t->exited = true;
  t->exit_code = exit_code;
  return exit_code;
}

long sched_wait_task_id(uint64_t id) { return host_wait_task(id); }
int sched_wait_task(struct task *t) {
  if (!t)
    return MOOSK_EINVAL;
  return (int)host_wait_task(t->id);
}
bool sched_aspace_handoff(void *aspace) {
  (void)aspace;
  return false;
}

static struct task *task_alloc(moosk::strref name) {
  struct task *t = new task(); /* member ctors run; fields are initialized */
  if (!t)
    return NULL;
  t->name = moosk::refcnt<moosk::string>(moosk::string(name));
  t->init_cwd = "/";
  t->id = next_task_id++;
  t->caps = MOOSK_CAP_ALL;
  t->allnext = task_list;
  task_list = t;
  return t;
}

int task_create(moosk::strref name, moosk::fn<void(struct task *)> fn) {
  struct task *t = task_alloc(name);
  if (!t)
    return MOOSK_ENOMEM;
  t->fn = fn;
  return (int)t->id;
}

struct task *task_create_user(moosk::strref name, void *aspace, uintptr_t entry,
                              uintptr_t usp, int argc, uintptr_t argv_va,
                              bool wait, const long *dup_fd,
                              const struct vfs_file *dup_file) {
  /* allocate the trapframe BEFORE the task: task_alloc links t into
   * task_list, so failing after it would leak a listed task */
  struct trapframe *tf = new trapframe{};
  if (!tf)
    return NULL;
  struct task *t = task_alloc(name);
  if (!t) {
    delete tf;
    return NULL;
  }
  t->aspace = aspace;
  t->owns_aspace = true;
  t->parent = g_current;
  t->hold = wait;
  t->state = T_READY;
  if (g_current) {
    t->init_cwd = g_current->init_cwd;
    t->con = g_current->con; /* console inheritance, like task_create_user */
  }
  if (dup_fd)
    for (int i = 0; i < 2; i++)
      t->dup_fd[i] = dup_fd[i];
  if (dup_file)
    for (int i = 0; i < 2; i++)
      t->dup_file[i] = dup_file[i];
  moos::hal::user_tf_init(tf, entry, usp, (unsigned long)argc, argv_va);
  t->userframe = tf;
  return t;
}

struct task *task_create_thread(moosk::strref name, void *aspace,
                                uintptr_t entry, uintptr_t arg,
                                uintptr_t ustack_top, bool wait) {
  (void)name;
  (void)aspace;
  (void)entry;
  (void)arg;
  (void)ustack_top;
  (void)wait;
  return NULL; /* hosted v1: no threads */
}

/* init task for the runner's own context: it gets a (host) address space so
 * the syscall layer's mmap path works for runner-driven syscalls too */
struct task *host_init_task(void) {
  if (!g_init) {
    g_init = task_alloc("init");
    g_init->aspace = moos::hal::aspace_create();
    g_init->owns_aspace = false;
    g_current = g_init;
  }
  return g_init;
}

/* ---- shell printf shim (elf.cc's SHELL_CMD and console.cc use it) ---- */
static void con_emit(void *oarg, char c) {
  con_putc((struct console *)oarg, c);
}
void sh_printf(struct console *con, const char *fmt, ...) {
  if (!con)
    return;
  moosk::guard<sleep_lock> g(&con->tx);
  va_list ap;
  va_start(ap, fmt);
  moosk_vprintf(con_emit, con, fmt, ap);
  va_end(ap);
}
void sh_printf_locked(struct console *con, const char *fmt, ...) {
  if (!con)
    return;
  va_list ap;
  va_start(ap, fmt);
  moosk_vprintf(con_emit, con, fmt, ap);
  va_end(ap);
}
void shell_run(struct console *con) { (void)con; }

} /* namespace moos */
