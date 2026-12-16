/* host-harts.hh — shared state between the host runner's emulator TUs
 * (host-harts.cc, host-trap.cc, host-devices.cc). Helper-internal, not part
 * of the guest kernel. */
#ifndef HOST_HARTS_HH
#define HOST_HARTS_HH

#if defined(__APPLE__) && defined(__aarch64__)
#define _XOPEN_SOURCE 700
#endif

#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <time.h>
#include <ucontext.h>

#include "host-bm.hh"
#include "host-trapframe.hh"

#define HOSTBM_MAX_HARTS 8
#define HOSTBM_EXC_DEPTH 4

struct hostbm_hart {
  unsigned id;
  uint64_t mpidr;
  pthread_t thread;
  bool thread_started; /* pthread exists */
  bool online;         /* started via PSCI CPU_ON */
  /* secondary entry (set by PSCI CPU_ON, already load-delta adjusted) */
  uintptr_t entry;
  uint64_t entry_ctx;
  /* emulated EL1/EL0 register file */
  uint64_t daif, spsel, cpacr, tpidr_el1, vbar, sctlr, mair, tcr, ttbr0;
  uint64_t elr, spsr, sp_el0, esr, far, fpcr, fpsr;
  uint64_t cntp_ctl, cntp_tval;
  int cur_el;       /* 0 = running guest EL0, 1 = EL1 (kernel) */
  int in_exception; /* inside the emulated trap handler (elr/spsr live) */
  /* interrupt state: pending/enabled bitmaps (intids < 64) */
  uint64_t irq_pending;
  uint64_t irq_enabled;
  /* the register context saved on preemption (timer IRQ entry) */
  struct host_trapframe tf;
  /* idle (wfi) */
  pthread_mutex_t mu;
  pthread_cond_t cv;
  bool in_wfi;
  bool stop;
  uint64_t timer_deadline_ns; /* CNTP_TVAL expiry, 0 = disarmed */
};

/* Darwin arm64 zeroes x18 (the platform register) on signal resume, so an
 * emulated write to x18 through the ucontext is lost. Writes to x18 are
 * instead routed through a per-hart 16-byte trampoline in an RWX page inside
 * emulated RAM (patched by the trap handler, executed natively):
 *   ldr x18, [pc, #8]   ; value slot
 *   b   <ret>           ; patched per use
 *   .quad value
 */
#define HOSTBM_TRAMP_BASE 0x10100000000UL /* outside guest RAM; needs MAP_JIT  \
                                           */
#define HOSTBM_TRAMP_SIZE 16UL
extern uintptr_t hostbm_tramp_base;
uintptr_t hostbm_tramp_addr(unsigned hart); /* trampoline base for a hart */
/* patch hart's trampoline to set x18 = val and branch to ret; returns the
 * trampoline address to resume at */
uintptr_t hostbm_tramp_set(struct hostbm_hart *h, uint64_t val, uint64_t ret);
void hostbm_tramp_init(void);

extern struct hostbm_hart hostbm_harts[HOSTBM_MAX_HARTS];
extern unsigned hostbm_nharts;
extern uintptr_t hostbm_ram_base;
extern size_t hostbm_ram_size;
extern int hostbm_stop; /* PSCI SYSTEM_OFF: all harts wind down */
#define HOSTBM_SHARE_MAX 4096
extern char hostbm_share[HOSTBM_SHARE_MAX]; /* host dir backing hostfs/9p */

struct hostbm_hart *hostbm_hart_self(void);

/* inject an interrupt into a hart: pending + deliver now when called from
 * that hart's own signal handler (uc != NULL), else just pend + SIGUSR1 */
void hostbm_inject_irq(struct hostbm_hart *h, uint32_t intid, ucontext_t *uc);
/* exception entry: redirect uc into the guest's vector table */
void hostbm_enter_exception(struct hostbm_hart *h, ucontext_t *uc,
                            uint32_t vec_off, uint64_t elr, uint64_t spsr,
                            uint64_t esr);
/* device models (host-devices.cc): return true when addr is an emulated
 * device register (val filled / consumed) */
bool hostbm_mmio_read(uintptr_t addr, unsigned width, uint64_t *val);
bool hostbm_mmio_write(uintptr_t addr, unsigned width, uint64_t val);
/* PSCI call from an hvc/smc emulation: returns the x0 result */
long hostbm_psci(struct hostbm_hart *h, long fn, long a1, long a2, long a3);
/* arm/disarm the hart's timer signal from the emulated CNTP regs */
void hostbm_timer_rearm(struct hostbm_hart *h);

/* install the process-wide signal handlers / build the blocked set */
void hostbm_install_handlers(void);
void hostbm_block_signals(sigset_t *set);

/* PSCI CPU_ON: start (or wake) a secondary hart at entry(ctx) */
void hostbm_secondary_start(struct hostbm_hart *h, uintptr_t entry,
                            uint64_t ctx);
/* PSCI SYSTEM_OFF: wake everything so the runner can wind down */
void hostbm_wake_all(void);
extern int hostbm_guest_idled;
int hostbm_console_rx_pending(void); /* set once any hart first wfi's */
/* set the calling thread's hart (tl_hart in host-trap.cc) */
void hostbm_set_tl(struct hostbm_hart *h);

#endif /* HOST_HARTS_HH */
