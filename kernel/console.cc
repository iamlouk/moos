/* Console channels: boot uart (0) + extra registered channels. */
#include <stddef.h>

#include "config.hh"
#include "console.hh"
#include "hal.hh"
#include "printk.hh"
#include "shell.hh"
#include "smp.hh"
#include "trap.hh"
namespace moos {

#define NCONSOLES cfg::con_nconsoles

static struct console consoles[NCONSOLES];
static unsigned nconsoles;

int console_init(const struct uart_ops *ops, uintptr_t base,
                 uint32_t clock_hz) {
  if (!ops)
    return -1;
  struct console *c = console_register(ops, base);
  if (!c)
    return -1;
  ops->init(base, clock_hz);
  return 0;
}

/* boot/registration context, pre-scheduler: single-threaded, no locks
 * exist yet, so the waitq init below is legitimately unguarded */
struct console *console_register(const struct uart_ops *ops,
                                 uintptr_t base) MOOSK_NO_TSA {
  if (nconsoles >= NCONSOLES || !ops)
    return NULL;
  struct console *c = &consoles[nconsoles++];
  c->ops = ops;
  c->base = base;
  c->rx_wq.head = NULL;
  c->pollers = NULL;
  c->tx = sleep_lock("console tx");
  return c;
}

struct console *console_boot(void) { return &consoles[0]; }

moosk::strref console_name(void) {
  return consoles[0].ops ? consoles[0].ops->name : "none";
}

/* TRIPWIRE (permanent): a byte emitted outside a tx region owned by the
 * EMITTING task interleaves with another hart's line. The emitter is
 * identified by the LIVE STACK owner, not sched_current():
 * pick_next_locked publishes pc->current BEFORE the context switch, so in
 * that window sched_current() transiently names another task while the old
 * stack is still executing — comparing against it false-fired here (the
 * rv64 -smp 4 echo_c flake). The live stack is ground truth.
 *
 * Every console entry point that reaches the driver must run this, not just
 * con_putc: con_puts used to bypass it entirely, so an unlocked caller
 * interleaved silently instead of panicking. IRQ context never gets here
 * (printk defers there, see printk.cc) and neither does the pre-scheduler
 * boot context (tx.owner stays NULL, and sched_stack_task finds no task). */
static void tx_region_check(struct console *c, const void *sp,
                            moosk::strref what, void *caller) MOOSK_NO_TSA;
static void tx_region_check(struct console *c, const void *sp,
                            moosk::strref what, void *caller) {
  struct task *cur = sched_current();
  struct task *emitter = sched_stack_task(sp);
  struct task *owner = __atomic_load_n(&c->tx.owner, __ATOMIC_ACQUIRE);
  if (!sched_started() || owner == emitter)
    return;
  moosk::strref sw_where;
  moosk::strref sw_prev, sw_next;
  unsigned sw_seq;
  sched_last_switch(this_cpu()->id, &sw_where, &sw_prev, &sw_next, &sw_seq);
  panic("console: %v outside tx region (owner %v@%p, emitter %v@%p, current "
        "%v@%p, cpu %u, busy %d, depth %u, caller %p, irq %d trap %d inirq %d, "
        "sp %p, lastsw %v->%v@%u#%u/%v)\n",
        what, owner ? owner->name->arg() : moosk::strarg{"none", 4},
        (void *)owner,
        emitter ? emitter->name->arg() : moosk::strarg{"none", 4},
        (void *)emitter, cur ? cur->name->arg() : moosk::strarg{"none", 4},
        (void *)cur, this_cpu()->id, (int)c->tx.busy, c->tx.depth, caller,
        cur ? (int)cur->irq_depth : -1, cur ? (int)cur->trap_depth : -1,
        (int)trap_in_irq(), sp, sw_prev.arg(), sw_next.arg(), this_cpu()->id,
        sw_seq, sw_where.arg());
}

void con_putc(struct console *c, char ch) {
  tx_region_check(c, &ch, moosk::strref(&ch, 1), __builtin_return_address(0));
  if (c->ops)
    c->ops->putc(c->base, ch);
}

void con_puts(struct console *c, moosk::strref s) {
  tx_region_check(c, &s, s, __builtin_return_address(0));
  if (c->ops)
    c->ops->puts(c->base, s);
}

/* tx region lock: printers sleep inside (vserial per-char completion),
 * so this is a sleeping lock, not irq-off. The tx path re-enables
 * irqs itself while waiting (con_getc shape). The CLAIM must be an
 * atomic test-and-set: multiple harts print concurrently (SMP) and a
 * plain flag read/write lets two printers interleave on the uart.
 * The lock itself — claim + owner recording + tripwires — is the shared
 * sleep_lock (sched.hh). */
bool con_puts_if_free(struct console *c, moosk::strref s) MOOSK_NO_TSA;
bool con_puts_if_free(struct console *c, moosk::strref s) {
  /* try/unlock is invisible to -Wthread-safety (try_lock is unannotated,
   * like spinlock's), hence MOOSK_NO_TSA above */
  if (!c->tx.try_lock("con_puts_if_free"))
    return false;
  tx_region_check(c, &s, s, __builtin_return_address(0));
  if (c->ops)
    c->ops->puts(c->base, s);
  c->tx.unlock("con_puts_if_free");
  return true;
}

int con_getc_nb(struct console *c) { return c->ops ? c->ops->getc_nb() : -1; }

bool con_rx_pending(struct console *c) {
  return c->ops && c->ops->rx_pending ? c->ops->rx_pending() : false;
}

unsigned con_rx_drops(struct console *c) {
  return c->ops && c->ops->rx_drops ? c->ops->rx_drops() : 0;
}

/* pred for con_getc: a byte is buffered on this channel */
static bool rx_ready(void *ctx) {
  struct console *c = (struct console *)ctx;
  return con_rx_pending(c);
}

/* blocking read: sleeps the task until the channel has a byte. Irq state is
 * saved/restored, not disabled/enabled: the wait needs irqs off, but a
 * caller that already had them off must not get them re-enabled */
int con_getc(struct console *c) {
  if (!c->ops)
    return -1;
  if (!sched_started())
    return con_getc_nb(c); /* boot context: poll */
  uint64_t ie = hal::hal_irq_save();
  for (;;) {
    sched_wait_until(&c->rx_wq, rx_ready, c);
    int ch = con_getc_nb(c);
    if (ch >= 0) {
      hal::hal_irq_restore(ie);
      return ch;
    }
  }
}

/* wake every task parked on this channel by poll(2); call wherever rx
 * input arrives */
static void wake_pollers(struct console *c) { sched_wake_pollers(c->pollers); }

void console_rx_isr_con(struct console *c) {
  if (c->ops && c->ops->rx_isr)
    c->ops->rx_isr();
  sched_wake_all(&c->rx_wq);
  wake_pollers(c);
}

void con_rx_push(struct console *c, char ch) {
  if (c->ops && c->ops->rx_push)
    c->ops->rx_push(ch);
  sched_wake_all(&c->rx_wq);
  wake_pollers(c);
}

/* register/remove a poller's waitq on the channel (shared list ops in
 * vfs.cc; they take sched_lock themselves) */
void con_poll_arm(struct console *c, struct vfs_poll_link *l) {
  vfs_poll_link_push(&c->pollers, l);
}

void con_poll_disarm(struct console *c, struct vfs_poll_link *l) {
  vfs_poll_link_remove(&c->pollers, l);
}

void console_putc(char c) { con_putc(console_boot(), c); }
void console_puts(moosk::strref s) { con_puts(console_boot(), s); }
int console_getc(void) { return con_getc(console_boot()); }
int console_getc_nb(void) { return con_getc_nb(console_boot()); }

void console_irq_enable(void) {
  struct console *c = console_boot();
  if (c->ops)
    c->ops->irq_enable(c->base);
}

void console_rx_isr(void) { console_rx_isr_con(console_boot()); }

/* Input loss is invisible otherwise: a dropped byte just makes a command
 * line wrong, and the failure shows up somewhere else entirely. */
SHELL_CMD("console", "per-channel console state (rx drops)",
          [](struct console *con, int, const moosk::strref *) {
            for (unsigned i = 0; i < nconsoles; i++) {
              struct console *c = &consoles[i];
              sh_printf(con, "console %u: %v rx drops %u\n", i,
                        c->ops ? c->ops->name : "none", con_rx_drops(c));
            }
            return 0;
          });
} /* namespace moos */
