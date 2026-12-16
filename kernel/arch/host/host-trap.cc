/* host-trap.cc — the host runner's trap emulation. EL1 sysregs and privileged
 * instructions trap via SIGILL, device MMIO (unmapped low window) via SIGSEGV
 * into the models, SIGPROF is the per-hart timer IRQ and SIGUSR1 carries
 * cross-hart IPIs / device IRQs. The guest's own trap frame is the register
 * context: the interrupting ucontext is the preemption point and exception
 * entry only redirects pc into the guest's vector table. */
#if defined(__APPLE__) && defined(__aarch64__)
#define _XOPEN_SOURCE 700
#endif

#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>
#include <sys/mman.h>

#include "host-harts.hh"

/* guest vector table offsets: sync/irq taken from EL1 and from EL0 */
#define VEC_SYNC_EL1 0x200u
#define VEC_IRQ_EL1 0x280u
#define VEC_SYNC_EL0 0x600u
#define VEC_IRQ_EL0 0x680u
/* pstate bits 9:6 (D,A,I,F) are the DAIF field; DAIF_MASK masks all four */
#define DAIF_MASK 0x3c0u
#define DAIF_I 0x80u
/* "no pending interrupt" as reported by the GIC CPU interface */
#define IRQ_SPURIOUS 1020u
#define IRQ_NONE 1023u     /* lowest_pending: no enabled irq is pending */
#define HART_UNKNOWN 0xffu /* a signal arrived with no hart thread state */

/* the privileged instructions the kernel issues, as trap keys */
#define INSN_ERET 0xd69f03e0u
#define INSN_WFI 0xd503207fu
#define INSN_WFE 0xd503205fu
#define INSN_HVC0 0xd4000002u /* PSCI conduit */
#define INSN_SMC0 0xd4000003u

/* PSCI function ids the emulation answers */
#define PSCI_FN_CPU_ON 0xC4000003u
#define PSCI_FN_SYSTEM_OFF 0x84000008u
#define PSCI_FN_SYSTEM_RESET 0x84000009u

static __thread struct hostbm_hart *tl_hart;

struct hostbm_hart *hostbm_hart_self(void) { return tl_hart; }
void hostbm_set_tl(struct hostbm_hart *h) { tl_hart = h; }

/* Darwin arm64 thread state: __x[0..28] are x0..x28, then __fp (x29) and
 * __lr (x30), so 29/30 map explicitly. */
static inline uint64_t get_reg(ucontext_t *uc, unsigned i) {
  if (i == 31)
    return 0; /* xzr */
  if (i == 29)
    return uc->uc_mcontext->__ss.__fp;
  if (i == 30)
    return uc->uc_mcontext->__ss.__lr;
  return uc->uc_mcontext->__ss.__x[i];
}
static inline void set_reg(ucontext_t *uc, unsigned i, uint64_t v) {
  if (i == 31)
    return; /* xzr */
  if (i == 29) {
    uc->uc_mcontext->__ss.__fp = v;
    return;
  }
  if (i == 30) {
    uc->uc_mcontext->__ss.__lr = v;
    return;
  }
  uc->uc_mcontext->__ss.__x[i] = v;
}

static inline uint64_t get_pc(ucontext_t *uc) {
  return uc->uc_mcontext->__ss.__pc;
}
static inline void set_pc(ucontext_t *uc, uint64_t pc) {
  uc->uc_mcontext->__ss.__pc = pc;
}
static inline void skip_insn(ucontext_t *uc) { set_pc(uc, get_pc(uc) + 4); }
static inline void set_sp(ucontext_t *uc, uint64_t sp) {
  uc->uc_mcontext->__ss.__sp = sp;
}
static inline uint64_t get_sp(ucontext_t *uc) {
  return uc->uc_mcontext->__ss.__sp;
}
static inline void set_cpsr(ucontext_t *uc, uint32_t cpsr) {
  uc->uc_mcontext->__ss.__cpsr = cpsr;
}

/* Darwin zeroes x18 (the platform register) on signal resume, so an emulated
 * write to x18 via the ucontext is lost. The guest is built -ffixed-x18 and
 * keeps no live state there (its sp guard is restarted after a resume), so a
 * raw write suffices. */
static inline void emulate_reg_write(ucontext_t *uc, unsigned rt, uint64_t v) {
  set_reg(uc, rt, v);
  skip_insn(uc);
}

static uint64_t now_ns(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

static void dump_and_die(struct hostbm_hart *h, ucontext_t *uc, const char *why,
                         uint32_t insn) {
  fprintf(stderr,
          "moos-host: hart %u fatal: %s at pc=%llx insn=%08x sp=%llx tid=%p\n",
          h ? h->id : HART_UNKNOWN, why, (unsigned long long)get_pc(uc), insn,
          (unsigned long long)get_sp(uc), (void *)pthread_self());
  if (h && uc)
    for (unsigned i = 0; i < 31; i += 4)
      fprintf(stderr, "  x%u=%016llx x%u=%016llx x%u=%016llx x%u=%016llx\n", i,
              (unsigned long long)get_reg(uc, i), i + 1,
              (unsigned long long)get_reg(uc, i + 1), i + 2,
              (unsigned long long)get_reg(uc, i + 2), i + 3,
              (unsigned long long)get_reg(uc, i + 3));
  abort();
}

/* Darwin zeroes x18 (the platform register) when it resumes a thread from a
 * signal, and the guest's trap entry keeps the guard bound in x18 while its
 * restartable sp guard runs (trap_entry.S, trap_sp_guard_begin/end). The guard
 * only reads x18 and only compares sp, so re-entering it from its start is
 * exact — and mandatory for every pc inside it, whether that pc is resumed
 * directly or saved as an exception's elr: a nested exception taken inside the
 * guard enters through the interrupt vector, whose prologue saves the (zeroed)
 * x18 and never reloads it, so its eret back to the guard's second instruction
 * would fault at address 0. */
static uint64_t guard_restart(uint64_t pc) {
  if (pc - hostbm_guard_lo >= hostbm_guard_hi - hostbm_guard_lo)
    return pc;
  fprintf(stderr,
          "moos-host: trap entry guard restart: resume pc %#llx was inside "
          "[%#lx, %#lx)\n",
          (unsigned long long)pc, (unsigned long)hostbm_guard_lo,
          (unsigned long)hostbm_guard_hi);
  return hostbm_guard_lo;
}

/* a trap handler's last act: see guard_restart */
static void trap_guard_fixup(ucontext_t *uc) {
  set_pc(uc, guard_restart(get_pc(uc)));
}

/* A nested trap signal would run two handlers on one ucontext and corrupt the
 * redirected guest state (sa_mask already blocks it; this is the tripwire). */
static __thread int t_in_trap;

/* every trap handler: guard, emulate, then repair a resume inside the guard */
#define TRAP_HANDLER(name)                                                     \
  static void name##_handler_impl(int sig, siginfo_t *si, void *vuc);          \
  static void name##_handler(int sig, siginfo_t *si, void *vuc) {              \
    if (t_in_trap) {                                                           \
      static const char msg[] = "moos-host: NESTED trap signal in handler\n";  \
      write(2, msg, sizeof(msg) - 1);                                          \
      _exit(133);                                                              \
    }                                                                          \
    t_in_trap = 1;                                                             \
    name##_handler_impl(sig, si, vuc);                                         \
    t_in_trap = 0;                                                             \
    trap_guard_fixup((ucontext_t *)vuc);                                       \
  }

/* level of the emulated exception stacks an ELR/SPSR/ESR access lands in */
static inline unsigned cur_exc(struct hostbm_hart *h) {
  return h->in_exception > 0 ? (unsigned)h->in_exception - 1 : 0;
}

/* SPSR the guest would see for an exception taken right now at this level */
static uint64_t guest_spsr(struct hostbm_hart *h) {
  uint64_t spsr = ((h->daif >> 6) & 0xfu) << 6; /* pre-exception DAIF */
  spsr |= h->cur_el == 0 ? 0 : 0x5;             /* EL1h mode */
  return spsr;
}

void hostbm_enter_exception(struct hostbm_hart *h, ucontext_t *uc,
                            uint32_t vec_off, uint64_t elr, uint64_t spsr,
                            uint64_t esr) {
  /* nesting is allowed up to HOSTBM_EXC_DEPTH: the guest may unmask DAIF.I
   * inside a handler and real hardware would take a pending irq nested —
   * refusing to nest deadlocks a handler that idles with a pending irq */
  if (h->in_exception >= HOSTBM_EXC_DEPTH)
    dump_and_die(h, uc, "exception nesting exceeds HOSTBM_EXC_DEPTH", 0);
  elr = guard_restart(elr); /* the eret must re-enter the guard, not mid-way */
  unsigned i = (unsigned)h->in_exception;
  h->elr_stack[i] = elr;
  h->spsr_stack[i] = spsr;
  h->esr_stack[i] = esr;
  /* an exception from EL0 runs on SP_EL1, never on the user stack; SP_EL0 is
   * banked and read back by the guest (msr SP_EL0) before any eret */
  if (h->cur_el == 0) {
    h->sp_el0 = get_sp(uc);
    set_sp(uc, h->sp_el1);
  }
  h->cur_el = 1;
  h->in_exception++;
  h->daif = DAIF_MASK; /* taking an exception to EL1h masks DAIF */
  set_pc(uc, h->vbar + vec_off);
  set_cpsr(uc, (uint32_t)(spsr & 0xF0000000u)); /* NZCV */
}

static uint32_t lowest_pending(struct hostbm_hart *h) {
  uint64_t m = h->irq_pending & h->irq_enabled;
  if (!m)
    return IRQ_NONE;
  uint32_t id = 0;
  while (!(m & 1))
    m >>= 1, id++;
  return id;
}

static bool irqs_deliverable(struct hostbm_hart *h) {
  return !(h->daif & DAIF_I) && (h->irq_pending & h->irq_enabled) != 0;
}

/* deliver the lowest pending enabled IRQ right now (uc = the interrupted
 * guest context): a tick may preempt the guest at any instruction boundary,
 * exactly like the timer irq on qemu/virt */
static void deliver_now(struct hostbm_hart *h, ucontext_t *uc) {
  if (h->in_exception >= HOSTBM_EXC_DEPTH)
    return; /* nesting depth cap; the irq stays pending for the next unmask */
  uint32_t intid = lowest_pending(h);
  if (intid >= IRQ_SPURIOUS)
    return;
  hostbm_enter_exception(h, uc, h->cur_el == 0 ? VEC_IRQ_EL0 : VEC_IRQ_EL1,
                         get_pc(uc), guest_spsr(h), 0);
}

void hostbm_inject_irq(struct hostbm_hart *h, uint32_t intid, ucontext_t *uc) {
  if (intid >= HOSTBM_IRQ_MAX)
    return;
  if (uc) {
    /* called from the hart's own signal handler: no lock needed (same
     * thread); deliver only into guest code, because a host-context
     * interrupt must not record a host pc as the guest's elr */
    h->irq_pending |= 1ull << intid;
    if (h->in_guest && !h->in_wfi && irqs_deliverable(h))
      deliver_now(h, uc);
    return;
  }
  /* cross-thread injection: pend under h->mu AND wake the wfi condvar. A
   * bare pthread_kill cannot wake a hart blocked in do_wfi's cond_wait —
   * that wait runs inside the (masked) trap signal handler, so the signal
   * stays pending and is never delivered. */
  pthread_mutex_lock(&h->mu);
  h->irq_pending |= 1ull << intid;
  bool in_wfi = h->in_wfi;
  if (in_wfi)
    pthread_cond_signal(&h->cv);
  pthread_mutex_unlock(&h->mu);
  if (h->thread_started && !in_wfi)
    pthread_kill(h->thread, SIGUSR1); /* running guest: deliver via handler */
}

long hostbm_psci(struct hostbm_hart *h, long fn, long a1, long a2, long a3) {
  (void)h;
  switch ((uint64_t)fn) {
  case PSCI_FN_CPU_ON: { /* (target_mpidr, entry, context) */
    for (unsigned i = 0; i < hostbm_nharts; i++) {
      if (hostbm_harts[i].mpidr == (uint64_t)a1) {
        hostbm_secondary_start(&hostbm_harts[i], (uintptr_t)a2, (uint64_t)a3);
        return 0;
      }
    }
    return -1; /* no such hart */
  }
  case PSCI_FN_SYSTEM_OFF:
  case PSCI_FN_SYSTEM_RESET:
    hostbm_stop = 1;
    hostbm_wake_all();
    return 0;
  default:
    return -1; /* NOT_SUPPORTED */
  }
}

/* mrs/msr key: the encoding with bit21 (direction) and Rt masked off */
#define K(e) ((uint32_t)((e) & 0xFFDFFFE0u))

/* the two registers whose writes rearm the hart's timer signal */
#define CNTP_CTL_KEY K(0xd51be220)
#define CNTP_TVAL_KEY K(0xd51be200)
#define DAIF_KEY K(0xd53b4220)

enum sysreg_kind {
  SR_RW,       /* plain storage at off */
  SR_EXC,      /* per-exception-level storage at off */
  SR_RO_MPIDR, /* read-only, value from the hart */
  SR_RO_CNTPCT,
  SR_RO_CNTFRQ,
  SR_RO_CURRENT_EL,
  SR_RO_IAR, /* GIC claim: the lowest pending intid */
  SR_EOIR,   /* GIC complete: clears the pending bit */
  SR_SGI,    /* GIC send-SGI request */
  SR_IGNORE, /* accepted and dropped: no hardware behind it */
};

struct sysreg {
  uint32_t key;
  enum sysreg_kind kind;
  uint16_t off; /* offsetof into struct hostbm_hart (SR_RW / SR_EXC) */
};

#define SR_STORE(e, member) {K(e), SR_RW, offsetof(struct hostbm_hart, member)}
#define SR_EXC_STORE(e, member)                                                \
  {K(e), SR_EXC, offsetof(struct hostbm_hart, member)}

static const struct sysreg SYSREGS[] = {
    SR_STORE(0xd53b4220, daif),
    SR_STORE(0xd5384200, spsel),
    SR_STORE(0xd5381040, cpacr),
    SR_STORE(0xd538d080, tpidr_el1),
    SR_STORE(0xd538c000, vbar),
    SR_STORE(0xd5381000, sctlr),
    SR_STORE(0xd538a200, mair),
    SR_STORE(0xd5382040, tcr),
    SR_STORE(0xd5382000, ttbr0),
    SR_STORE(0xd5384100, sp_el0),
    SR_STORE(0xd5386000, far),
    SR_STORE(0xd53b4400, fpcr),
    SR_STORE(0xd53b4420, fpsr),
    SR_STORE(0xd51be220, cntp_ctl),       /* CNTP_CTL_EL0 */
    SR_STORE(0xd51be200, cntp_tval),      /* CNTP_TVAL_EL0 */
    SR_EXC_STORE(0xd5384020, elr_stack),  /* ELR_EL1 */
    SR_EXC_STORE(0xd5384000, spsr_stack), /* SPSR_EL1 */
    SR_EXC_STORE(0xd5385200, esr_stack),  /* ESR_EL1 */
    {K(0xd53800a0), SR_RO_MPIDR, 0},      /* MPIDR_EL1 */
    {K(0xd53be020), SR_RO_CNTPCT, 0},     /* CNTPCT_EL0 */
    {K(0xd53be000), SR_RO_CNTFRQ, 0},     /* CNTFRQ_EL0 */
    {K(0xd5184240), SR_RO_CURRENT_EL, 0}, /* CurrentEL */
    {K(0xd518cc00), SR_RO_IAR, 0},        /* ICC_IAR1_EL1 */
    {K(0xd518cc20), SR_EOIR, 0},          /* ICC_EOIR1_EL1 */
    {K(0xd518cba0), SR_SGI, 0},           /* ICC_SGI1R_EL1 */
    {K(0xd518cca0), SR_IGNORE, 0},        /* ICC_SRE_EL1 */
    {K(0xd5184600), SR_IGNORE, 0},        /* ICC_PMR_EL1 */
    {K(0xd518cce0), SR_IGNORE, 0},        /* ICC_IGRPEN1_EL1 */
};

static uint64_t ro_sysreg_value(struct hostbm_hart *h, enum sysreg_kind kind) {
  switch (kind) {
  case SR_RO_MPIDR:
    return h->mpidr;
  case SR_RO_CNTPCT:
    return now_ns(); /* CNTFRQ is 1 GHz: ticks are host ns */
  case SR_RO_CNTFRQ:
    return HOSTBM_CNTFRQ;
  case SR_RO_CURRENT_EL:
    return 4; /* EL1 */
  default:
    return lowest_pending(h);
  }
}

static void sysreg_access(struct hostbm_hart *h, ucontext_t *uc,
                          uint32_t insn) {
  bool wr = !(insn & 0x00200000u); /* MSR has bit21 clear */
  unsigned rt = insn & 0x1f;
  uint32_t key = K(insn);
  uint64_t v = wr ? get_reg(uc, rt) : 0;
  for (const struct sysreg &s : SYSREGS) {
    if (s.key != key)
      continue;
    uint64_t *dst = (uint64_t *)((char *)h + s.off);
    switch (s.kind) {
    case SR_RW:
    case SR_EXC:
      if (s.kind == SR_EXC)
        dst += cur_exc(h);
      if (!wr) {
        emulate_reg_write(uc, rt, *dst);
        return;
      }
      *dst = v;
      skip_insn(uc);
      if (key == CNTP_CTL_KEY || key == CNTP_TVAL_KEY)
        hostbm_timer_rearm(h);
      else if (key == DAIF_KEY && irqs_deliverable(h))
        deliver_now(h, uc); /* unmasking takes a pending irq at once */
      return;
    case SR_EOIR:
      if (wr && (v & 0xffffff) < HOSTBM_IRQ_MAX)
        h->irq_pending &= ~(1ull << (v & 0xffffff));
      skip_insn(uc);
      return;
    case SR_SGI:
      if (wr) {
        uint32_t intid = (uint32_t)((v >> 24) & 0xfu);
        uint64_t targets = v & 0xffffu; /* Aff0 bitmask (flat mpidrs) */
        for (unsigned i = 0; i < hostbm_nharts; i++)
          if (targets & (1ull << (hostbm_harts[i].mpidr & 0xffu)))
            hostbm_inject_irq(&hostbm_harts[i], intid, NULL);
      }
      skip_insn(uc);
      return;
    case SR_IGNORE:
      skip_insn(uc);
      return;
    default: /* read-only */
      if (wr)
        skip_insn(uc);
      else
        emulate_reg_write(uc, rt, ro_sysreg_value(h, s.kind));
      return;
    }
  }
  dump_and_die(h, uc, "unemulated sysreg", insn);
}

static void do_wfi(struct hostbm_hart *h, ucontext_t *uc) {
  /* "scheduler is up" signal: only the boot hart's first wfi counts — it
   * only reaches wfi via the idle task after sched_run. */
  if (!__atomic_load_n(&hostbm_guest_idled, __ATOMIC_ACQUIRE) && h->id == 0) {
    __atomic_store_n(&hostbm_guest_idled, 1, __ATOMIC_RELEASE);
    /* input may have arrived while the guest was still booting: raise the
     * console rx irq now that the guest can take it */
    if (hostbm_console_rx_pending())
      moos_host_bm_raise_irq(0, HOSTBM_CONSOLE_IRQ);
  }
  pthread_mutex_lock(&h->mu);
  h->in_wfi = true;
  /* WFI wakes on any GIC-ENABLED pending irq, even while DAIF masks it (the
   * PE resumes but does not take the irq until unmasked) — waiting for
   * irqs_deliverable here would sleep forever inside a trap handler whose
   * DAIF.I is masked, wedging the hart with a pending rx irq */
  while (!hostbm_stop && !h->stop && !(h->irq_pending & h->irq_enabled))
    pthread_cond_wait(&h->cv, &h->mu);
  pthread_mutex_unlock(&h->mu);
  if (hostbm_stop || h->stop) {
    h->in_wfi = false;
    pthread_exit(NULL); /* poweroff: wind the hart thread down (from the wfi
                           signal-handler context — fine for the runner) */
  }
  skip_insn(uc); /* WFI returns to the next instruction */
  if (irqs_deliverable(h))
    deliver_now(h, uc); /* in_wfi still set: the idle-boundary delivery */
  h->in_wfi = false;
}

TRAP_HANDLER(sigill)
static void sigill_handler_impl(int sig, siginfo_t *si, void *vuc) {
  (void)sig;
  (void)si;
  ucontext_t *uc = (ucontext_t *)vuc;
  struct hostbm_hart *h = tl_hart;
  uint32_t insn = *(uint32_t *)get_pc(uc);
  switch (insn) {
  case INSN_ERET: { /* pop the emulated exception state */
    unsigned i = cur_exc(h);
    uint64_t spsr = h->spsr_stack[i], elr = h->elr_stack[i];
    if ((spsr & 0xf) == 0) {
      /* returning to EL0: SP_EL1 keeps the kernel stack, SP_EL0 the user one */
      h->sp_el1 = get_sp(uc);
      set_sp(uc, h->sp_el0);
      h->cur_el = 0;
    } else {
      h->cur_el = 1; /* SP_EL1 is the host sp already */
    }
    h->daif = ((spsr >> 6) & 0xfu) << 6; /* DAIF lives at pstate[9:6] */
    if (h->in_exception > 0)
      h->in_exception--; /* clamp: a boot-context eret has no matching entry */
    set_pc(uc, elr);
    set_cpsr(uc, (uint32_t)(spsr & 0xF0000000u));
    if (irqs_deliverable(h))
      deliver_now(h, uc); /* pending irq taken before resuming (may nest) */
    return;
  }
  case INSN_WFI:
  case INSN_WFE:
    do_wfi(h, uc);
    return;
  case INSN_HVC0: /* PSCI */
  case INSN_SMC0: {
    long r = hostbm_psci(h, (long)get_reg(uc, 0), (long)get_reg(uc, 1),
                         (long)get_reg(uc, 2), (long)get_reg(uc, 3));
    emulate_reg_write(uc, 0, (uint64_t)r);
    return;
  }
  default:
    break;
  }
  /* No svc handling: the host kernel owns every SVC instruction and would
   * run it as a host syscall. Guest syscalls are BRK (SIGTRAP). */
  if ((insn & 0xFFE0001Fu) == 0xD4200000u) /* brk */
    dump_and_die(h, uc, "brk", insn);
  if ((insn & 0xFFFF0000u) == 0xD5080000u || /* tlbi/at: the host TLB is ours */
      (insn & 0xFFFF0000u) == 0xD50B0000u) { /* dc: cache ops are no-ops */
    skip_insn(uc);
    return;
  }
  /* DAIFSet/DAIFClr share the MSR class but are not sysregs;
   * daifset#i = 0xd50340df | i<<8, daifclr#i = 0xd50340ff | i<<8 */
  if ((insn & 0xFFFFF0FFu) == 0xD50340DFu) {
    h->daif |= (uint64_t)((insn >> 8) & 0xf) << 6;
    skip_insn(uc);
    return;
  }
  if ((insn & 0xFFFFF0FFu) == 0xD50340FFu) {
    h->daif &= ~((uint64_t)((insn >> 8) & 0xf) << 6);
    skip_insn(uc);
    /* unmasking DAIF.I takes a pending irq at once: the guest re-arms its
     * one-shot timer inside the handler, so a tick pended while masked would
     * otherwise never be taken in a compute loop without an eret */
    if (irqs_deliverable(h))
      deliver_now(h, uc);
    return;
  }
  /* msr SPSel, #imm (immediate form, e.g. 0xd50041bf = SPSel #1) */
  if ((insn & 0xFFFFFFC0u) == 0xD5004180u) {
    h->spsel = (insn >> 6) & 3;
    skip_insn(uc);
    return;
  }
  if ((insn & 0xFFE00000u) == 0xD5200000u ||
      (insn & 0xFFE00000u) == 0xD5000000u) {
    sysreg_access(h, uc, insn);
    return;
  }
  dump_and_die(h, uc, "unemulated instruction", insn);
}

/* ESR_EL1 for a data abort (EC 0x25) the guest kernel has to handle */
#define ESR_EC_DATA_ABORT (0x25u << 26)

TRAP_HANDLER(sigsegv)
static void sigsegv_handler_impl(int sig, siginfo_t *si, void *vuc) {
  (void)sig;
  ucontext_t *uc = (ucontext_t *)vuc;
  struct hostbm_hart *h = tl_hart;
  uintptr_t a = (uintptr_t)si->si_addr; /* the faulting address */
  uint32_t insn = *(uint32_t *)get_pc(uc);
  /* only the (unscaled) LDR/STR integer forms reach the device models */
  bool unscaled = (insn & 0x3F000000u) == 0x38000000u;
  if (!unscaled && (insn & 0x3F000000u) != 0x39000000u)
    dump_and_die(h, uc, "undecodable faulting instruction", insn);

  unsigned size = (insn >> 30) & 3, opc = (insn >> 22) & 3;
  unsigned rt = insn & 0x1f;
  bool store = opc == 0 || opc == 2;
  /* width in BITS: 1<<size bytes, and opc == 3 is the byte-reversed form */
  unsigned width = opc == 3 ? 128u : (8u << size);
  uint64_t mask = width < 64 ? (1ull << width) - 1 : ~0ull;
  if ((a >= HOSTBM_DEV_WINDOW_BASE && a < HOSTBM_DEV_WINDOW_END) ||
      (a >= HOSTBM_PCIE_ECAM_BASE &&
       a < HOSTBM_PCIE_ECAM_BASE + HOSTBM_PCIE_ECAM_SIZE)) {
    uint64_t v = store ? get_reg(uc, rt) & mask : 0;
    if (!hostbm_mmio(store, a, width, &v))
      dump_and_die(h, uc,
                   store ? "mmio write to unknown device"
                         : "mmio read from unknown device",
                   insn);
    if (store)
      skip_insn(uc);
    else
      emulate_reg_write(uc, rt, v & mask);
    return;
  }
  if (a >= hostbm_ram_base && a < hostbm_ram_base + HOSTBM_RAM_SIZE) {
    /* guest RAM the host never mapped: hand the kernel a data abort so its
     * own fault path runs (loud, not silent) */
    h->far = a;
    hostbm_enter_exception(h, uc, h->cur_el == 0 ? VEC_SYNC_EL0 : VEC_SYNC_EL1,
                           get_pc(uc), guest_spsr(h), ESR_EC_DATA_ABORT);
    return;
  }
  fprintf(stderr, "moos-host: fault addr=%llx\n", (unsigned long long)a);
  dump_and_die(h, uc, "segv outside RAM/devices", insn);
}

TRAP_HANDLER(sigprof)
static void sigprof_handler_impl(int sig, siginfo_t *si, void *vuc) {
  (void)sig;
  (void)si;
  struct hostbm_hart *h = tl_hart;
  /* timer IRQ (PPI 30) when the emulated timer is enabled */
  if (h->cntp_ctl & 1)
    hostbm_inject_irq(h, HOSTBM_TIMER_PPI, (ucontext_t *)vuc);
}

TRAP_HANDLER(sigusr1)
static void sigusr1_handler_impl(int sig, siginfo_t *si, void *vuc) {
  (void)sig;
  (void)si;
  ucontext_t *uc = (ucontext_t *)vuc;
  struct hostbm_hart *h = tl_hart;
  if (h->in_guest && !h->in_wfi && irqs_deliverable(h))
    deliver_now(h, uc);
  /* else: wfi loop, host-context interrupt or masked — the pending bit
   * stays until deliverable */
}

/* TEST HOOK (tests/host/kernel-x18-guard.test): resume the guest at a chosen
 * byte offset inside the trap entry sp guard with x18 zeroed by the OS — the
 * state a Darwin return to user space leaves behind mid-guard, whatever caused
 * it (signal, syscall return, preemption). The guard must survive every offset,
 * because there is no offset a host return cannot land on. */
#define GUARD_INJECT_ENV "MOOS_HOST_TRAP_GUARD_INJECT"
static bool guard_inject(uint64_t *off) {
  static int armed = -1;
  if (armed < 0) {
    const char *v = getenv(GUARD_INJECT_ENV);
    armed = v != nullptr;
    *off = v ? strtoul(v, nullptr, 0) : 0;
    if (armed && *off >= hostbm_guard_hi - hostbm_guard_lo) {
      fprintf(stderr, "moos-host: %s wants guard+%lu, window is %lu bytes\n",
              GUARD_INJECT_ENV, (unsigned long)*off,
              (unsigned long)(hostbm_guard_hi - hostbm_guard_lo));
      abort();
    }
  }
  if (!armed)
    return false;
  armed = 0; /* one shot */
  return true;
}

/* Guest syscall trap (kernel/arch/arm64/trap.cc: BRK is the moosk syscall
 * instruction on aarch64). Injects the breakpoint exception the guest kernel
 * expects, with ELR at the BRK itself — the guest skips it. */
TRAP_HANDLER(sigtrap)
static void sigtrap_handler_impl(int sig, siginfo_t *si, void *vuc) {
  (void)sig;
  (void)si;
  ucontext_t *uc = (ucontext_t *)vuc;
  struct hostbm_hart *h = tl_hart;
  if (!h || h->cur_el != 0)
    dump_and_die(h, uc, "brk outside the guest's user mode",
                 *(uint32_t *)get_pc(uc));
  uint32_t insn = *(uint32_t *)get_pc(uc);
  uint64_t esr = ((uint64_t)0x3c << 26) | ((insn >> 5) & 0xffffu);
  hostbm_enter_exception(h, uc, VEC_SYNC_EL0, get_pc(uc), 0, esr);
  uint64_t off = 0;
  if (guard_inject(&off)) {
    set_pc(uc, hostbm_guard_lo + off);
    fprintf(stderr,
            "moos-host: trap entry guard injection: resuming at %#llx\n",
            (unsigned long long)(hostbm_guard_lo + off));
  }
}

TRAP_HANDLER(sigfatal)
static void sigfatal_handler_impl(int sig, siginfo_t *si, void *vuc) {
  ucontext_t *uc = (ucontext_t *)vuc;
  struct hostbm_hart *h = tl_hart;
  uint32_t insn = uc ? *(uint32_t *)get_pc(uc) : 0;
  fprintf(stderr, "moos-host: hart %u signal %d addr=%p pc=%llx insn=%08x\n",
          h ? h->id : HART_UNKNOWN, sig, si ? si->si_addr : NULL,
          uc ? (unsigned long long)get_pc(uc) : 0, insn);
  abort();
}

/* every signal the runner traps; masked inside any handler so that nested
 * delivery on one hart thread cannot corrupt the redirected guest state
 * (pending ones re-deliver on handler exit) */
static void trap_signal_set(sigset_t *set) {
  sigemptyset(set);
  static const int sigs[] = {SIGILL,  SIGSEGV, SIGBUS, SIGPROF,
                             SIGUSR1, SIGFPE,  SIGTRAP};
  for (int s : sigs)
    sigaddset(set, s);
}

void hostbm_install_handlers(void) {
  struct sigaction sa;
  memset(&sa, 0, sizeof(sa));
  trap_signal_set(&sa.sa_mask);
  /* SA_ONSTACK: handlers run on the hart's dedicated sigaltstack, because
   * the thread's sp while running guest code is a guest stack (a signal
   * frame pushed there can be clobbered by guest data). No SA_RESTART:
   * cond waits must see signals. */
  sa.sa_flags = SA_SIGINFO | SA_ONSTACK;
  static const struct {
    int sig;
    void (*handler)(int, siginfo_t *, void *);
  } HANDLERS[] = {
      {SIGILL, sigill_handler},   {SIGSEGV, sigsegv_handler},
      {SIGBUS, sigsegv_handler}, /* same dispatch: unmapped device pages */
      {SIGPROF, sigprof_handler}, {SIGUSR1, sigusr1_handler},
      {SIGFPE, sigfatal_handler}, {SIGTRAP, sigtrap_handler},
  };
  for (const auto &h : HANDLERS) {
    sa.sa_sigaction = h.handler;
    if (sigaction(h.sig, &sa, NULL) != 0) {
      fprintf(stderr, "moos-host: sigaction(%d) failed\n", h.sig);
      abort();
    }
  }
}

void hostbm_block_signals(sigset_t *set) { trap_signal_set(set); }
