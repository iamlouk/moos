/* host-trap.cc — the host runner's trap emulation: EL1 system registers and
 * privileged instructions of the guest kernel trap to the host (SIGILL on
 * macOS arm64 EL0) and are emulated here; device MMIO faults (SIGSEGV on the
 * unmapped low device window) dispatch to the device models; SIGPROF is the
 * per-hart timer IRQ (timeslice) and SIGUSR1 carries cross-hart IPIs / device
 * IRQs. The guest's own trap frame is the register context: the ucontext of
 * the interrupting signal is the preemption point, and exception entry only
 * redirects pc into the guest's vector table. */
#if defined(__APPLE__) && defined(__aarch64__)
#define _XOPEN_SOURCE 700
#endif

#include <signal.h>
#include <stdint.h>
#include <unistd.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <ucontext.h>
#include <sys/mman.h>

#include "host-harts.hh"

static __thread struct hostbm_hart *tl_hart;

struct hostbm_hart *hostbm_hart_self(void) { return tl_hart; }
void hostbm_set_tl(struct hostbm_hart *h) { tl_hart = h; }

/* Darwin arm64 thread state: __x[0..28] are x0..x28, then __fp (x29),
 * __lr (x30) — __x has only 29 entries, so map 29/30 explicitly. */
static inline uint64_t get_reg(ucontext_t *uc, unsigned i) {
  if (i == 31)
    return 0; /* xzr */
  if (i == 29)
    return uc->uc_mcontext->__ss.__fp;
  if (i == 30)
    return uc->uc_mcontext->__ss.__lr;
  return uc->uc_mcontext->__ss.__x[i];
}
static inline void set_reg_raw(ucontext_t *uc, unsigned i, uint64_t v) {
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
static inline void set_sp(ucontext_t *uc, uint64_t sp) {
  uc->uc_mcontext->__ss.__sp = sp;
}
static inline uint64_t get_sp(ucontext_t *uc) {
  return uc->uc_mcontext->__ss.__sp;
}
static inline void set_cpsr(ucontext_t *uc, uint32_t cpsr) {
  uc->uc_mcontext->__ss.__cpsr = cpsr;
}

/* Darwin arm64 zeroes x18 (the platform register) on signal resume, so an
 * emulated write to x18 via the ucontext is lost. The guest kernel never
 * keeps live state in x18 (trap_entry.S uses x0 as its mrs scratch, and its sp
 * guard tolerates a zeroed bound), so a plain raw write suffices; readback of
 * x18 in the same handler is best effort. */
static inline void set_reg(struct hostbm_hart *h, ucontext_t *uc, unsigned i,
                           uint64_t v) {
  (void)h;
  set_reg_raw(uc, i, v);
}

static inline void emulate_reg_write(struct hostbm_hart *h, ucontext_t *uc,
                                     unsigned rt, uint64_t v) {
  set_reg(h, uc, rt, v);
  set_pc(uc, get_pc(uc) + 4);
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
          h ? h->id : 0xffu, why, (unsigned long long)get_pc(uc), insn,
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

/* Darwin zeroes x18 when it resumes a thread from a signal. The guest's trap
 * entry keeps kva_lo in x18 while the restartable sp guard runs
 * (trap_entry.S, trap_sp_guard_begin/end): resuming inside that window would
 * continue with x18 == 0 and fault at address 0. Re-enter the guard instead —
 * it only compares sp, so re-running it is exact. */
static void trap_guard_fixup(ucontext_t *uc) {
  uint64_t pc = get_pc(uc);
  if (pc - hostbm_guard_lo < hostbm_guard_hi - hostbm_guard_lo) {
    fprintf(stderr,
            "moos-host: trap entry guard restart: resume pc %#llx was inside "
            "[%#lx, %#lx)\n",
            (unsigned long long)pc, (unsigned long)hostbm_guard_lo,
            (unsigned long)hostbm_guard_hi);
    set_pc(uc, hostbm_guard_lo);
  }
}

/* a trap handler's last act: see trap_guard_fixup */
#define TRAP_HANDLER(name)                                                     \
  static void name##_handler_impl(int sig, siginfo_t *si, void *vuc);          \
  static void name##_handler(int sig, siginfo_t *si, void *vuc) {              \
    name##_handler_impl(sig, si, vuc);                                         \
    trap_guard_fixup((ucontext_t *)vuc);                                       \
  }

/* current exception level for guest sysreg reads (ELR/SPSR/ESR_EL1) */
static inline unsigned cur_exc(struct hostbm_hart *h) {
  return h->in_exception > 0 ? (unsigned)h->in_exception - 1 : 0;
}

void hostbm_enter_exception(struct hostbm_hart *h, ucontext_t *uc,
                            uint32_t vec_off, uint64_t elr, uint64_t spsr,
                            uint64_t esr) {
  /* nesting is allowed up to HOSTBM_EXC_DEPTH: the guest may unmask DAIF.I
   * inside a handler and real hardware would take a pending irq nested —
   * refusing to nest deadlocks a handler that idles with a pending irq */
  if (h->in_exception >= HOSTBM_EXC_DEPTH)
    dump_and_die(h, uc, "exception nesting exceeds HOSTBM_EXC_DEPTH", 0);
  unsigned i = (unsigned)h->in_exception;
  h->elr_stack[i] = elr;
  h->spsr_stack[i] = spsr;
  h->esr_stack[i] = esr;
  /* an exception from EL0 runs on SP_EL1, never on the user stack (the
   * kernel's own stack is only reachable through the banked pointer) */
  if (h->cur_el == 0) {
    /* SP_EL0 is banked: the exception leaves the user's sp in it, and the
     * guest kernel reads it back (msr SP_EL0) before any eret */
    h->sp_el0 = get_sp(uc);
    set_sp(uc, h->sp_el1);
  }
  h->cur_el = 1;
  h->in_exception++;
  /* architecturally, taking an exception to EL1h masks DAIF */
  h->daif = 0x3c0;
  set_pc(uc, h->vbar + vec_off);
  set_cpsr(uc, (uint32_t)(spsr & 0xF0000000u)); /* NZCV */
}

static uint32_t lowest_pending(struct hostbm_hart *h) {
  uint64_t m = h->irq_pending & h->irq_enabled;
  if (!m)
    return 1023;
  uint32_t id = 0;
  while (!(m & 1))
    m >>= 1, id++;
  return id;
}

static bool irqs_deliverable(struct hostbm_hart *h) {
  return !(h->daif & 0x80u) && (h->irq_pending & h->irq_enabled) != 0;
}

/* deliver the lowest pending enabled IRQ right now (uc = the interrupted
 * guest context); a tick may preempt the guest at any instruction boundary,
 * exactly like the timer irq on qemu/virt */
static void deliver_now(struct hostbm_hart *h, ucontext_t *uc) {
  if (h->in_exception >= HOSTBM_EXC_DEPTH)
    return; /* nesting depth cap; the irq stays pending for the next unmask */
  uint32_t intid = lowest_pending(h);
  if (intid >= 1020)
    return;
  uint64_t elr = get_pc(uc);
  /* SPSR = pre-exception pstate: old DAIF field + EL1h mode */
  uint64_t spsr = ((h->daif >> 6) & 0xfu) << 6;
  spsr |= h->cur_el == 0 ? 0 : 0x5;
  hostbm_enter_exception(h, uc, h->cur_el == 0 ? 0x680 : 0x280, elr, spsr, 0);
}

void hostbm_inject_irq(struct hostbm_hart *h, uint32_t intid, ucontext_t *uc) {
  if (intid >= 64)
    return;
  if (uc) {
    /* called from the hart's own signal handler: no lock needed (same
     * thread), just pend and maybe deliver now — only when the interrupted
     * context is guest code (in_guest); a host-context interrupt must only
     * pend, else a host pc becomes the guest elr */
    h->irq_pending |= 1ull << intid;
    if (h->in_guest && !h->in_wfi && irqs_deliverable(h))
      deliver_now(h, uc);
    return;
  }
  /* cross-thread injection: pend under h->mu AND wake the wfi condvar. A
   * bare pthread_kill cannot wake a hart blocked in do_wfi's cond_wait —
   * that wait runs inside the (masked) trap signal handler, so the signal
   * stays pending and is never delivered; without the cond_signal the hart
   * would sleep forever with a pending irq (lost stdin / lost IPI). */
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
  case 0xC4000003: { /* CPU_ON(target_mpidr, entry, context) */
    for (unsigned i = 0; i < hostbm_nharts; i++) {
      if (hostbm_harts[i].mpidr == (uint64_t)a1) {
        hostbm_secondary_start(&hostbm_harts[i], (uintptr_t)a2, (uint64_t)a3);
        return 0;
      }
    }
    return -1; /* no such hart */
  }
  case 0x84000008: /* SYSTEM_OFF */
  case 0x84000009: /* SYSTEM_RESET */
    hostbm_stop = 1;
    hostbm_wake_all();
    return 0;
  default:
    return -1; /* NOT_SUPPORTED */
  }
}

#define K(e)                                                                   \
  ((uint32_t)((e) & 0xFFDFFFE0u)) /* mrs/msr key: drop bit21 + Rt              \
                                   */

static void sysreg_access(struct hostbm_hart *h, ucontext_t *uc,
                          uint32_t insn) {
  bool wr = !(insn & 0x00200000u); /* MSR has bit21 clear */
  unsigned rt = insn & 0x1f;
  uint32_t key = K(insn);
  uint64_t v = wr ? get_reg(uc, rt) : 0;
  uint64_t *dst = NULL;
  switch (key) {
  case K(0xd53b4220):
    dst = &h->daif;
    break; /* DAIF */
  case K(0xd5384200):
    dst = &h->spsel;
    break; /* SPSel */
  case K(0xd5381040):
    dst = &h->cpacr;
    break; /* CPACR_EL1 */
  case K(0xd538d080):
    dst = &h->tpidr_el1;
    break; /* TPIDR_EL1 */
  case K(0xd538c000):
    dst = &h->vbar;
    break; /* VBAR_EL1 */
  case K(0xd5381000):
    dst = &h->sctlr;
    break; /* SCTLR_EL1 */
  case K(0xd538a200):
    dst = &h->mair;
    break; /* MAIR_EL1 */
  case K(0xd5382040):
    dst = &h->tcr;
    break; /* TCR_EL1 */
  case K(0xd5382000):
    dst = &h->ttbr0;
    break; /* TTBR0_EL1 */
  case K(0xd5384020):
    dst = &h->elr_stack[cur_exc(h)];
    break; /* ELR_EL1 */
  case K(0xd5384000):
    dst = &h->spsr_stack[cur_exc(h)];
    break; /* SPSR_EL1 */
  case K(0xd5384100):
    dst = &h->sp_el0;
    break; /* SP_EL0 */
  case K(0xd5385200):
    dst = &h->esr_stack[cur_exc(h)];
    break; /* ESR_EL1 */
  case K(0xd5386000):
    dst = &h->far;
    break; /* FAR_EL1 */
  case K(0xd53b4400):
    dst = &h->fpcr;
    break; /* FPCR */
  case K(0xd53b4420):
    dst = &h->fpsr;
    break; /* FPSR */
  case K(0xd51be220):
    dst = &h->cntp_ctl;
    break; /* CNTP_CTL_EL0 */
  case K(0xd51be200):
    dst = &h->cntp_tval;
    break; /* CNTP_TVAL_EL0 */
  default:
    break;
  }
  if (dst) {
    if (wr)
      *dst = v;
    else {
      set_reg(h, uc, rt, *dst);
    }
    set_pc(uc, get_pc(uc) + 4);
    if (dst == &h->cntp_ctl || dst == &h->cntp_tval)
      hostbm_timer_rearm(h);
    if (dst == &h->daif && wr && irqs_deliverable(h))
      deliver_now(h, uc); /* msr daif unmasking takes a pending irq */
    return;
  }
  switch (key) {
  case K(0xd53800a0): /* MPIDR_EL1 (read-only) */
    if (!wr)
      emulate_reg_write(h, uc, rt, h->mpidr);
    else
      set_pc(uc, get_pc(uc) + 4);
    return;
  case K(0xd53be020): /* CNTPCT_EL0 */
    if (!wr)
      emulate_reg_write(h, uc, rt, now_ns());
    else
      set_pc(uc, get_pc(uc) + 4);
    return;
  case K(0xd53be000): /* CNTFRQ_EL0 */
    if (!wr)
      emulate_reg_write(h, uc, rt, HOSTBM_CNTFRQ);
    else
      set_pc(uc, get_pc(uc) + 4);
    return;
  case K(0xd5184240): /* CurrentEL: pretend EL1 */
    if (!wr)
      emulate_reg_write(h, uc, rt, 4);
    else
      set_pc(uc, get_pc(uc) + 4);
    return;
  case K(0xd518cca0):           /* ICC_SRE_EL1 */
  case K(0xd5184600):           /* ICC_PMR_EL1 */
  case K(0xd518cce0):           /* ICC_IGRPEN1_EL1 */
    set_pc(uc, get_pc(uc) + 4); /* accepted, no hardware behind them */
    return;
  case K(0xd518cc00): /* ICC_IAR1_EL1: claim */
    if (!wr)
      emulate_reg_write(h, uc, rt, lowest_pending(h));
    else
      set_pc(uc, get_pc(uc) + 4);
    return;
  case K(0xd518cc20): /* ICC_EOIR1_EL1 write: complete */
    if (wr) {
      uint32_t id = (uint32_t)(v & 0xffffff);
      if (id < 64)
        h->irq_pending &= ~(1ull << id);
    }
    set_pc(uc, get_pc(uc) + 4);
    return;
  case K(0xd518cba0): /* ICC_SGI1R_EL1 write: send SGI */
    if (wr) {
      uint32_t intid = (uint32_t)((v >> 24) & 0xfu);
      uint64_t targets = v & 0xffffu; /* Aff0 bitmask (flat mpidrs) */
      for (unsigned i = 0; i < hostbm_nharts; i++)
        if (targets & (1ull << (hostbm_harts[i].mpidr & 0xffu)))
          hostbm_inject_irq(&hostbm_harts[i], intid, NULL);
    }
    set_pc(uc, get_pc(uc) + 4);
    return;
  default:
    dump_and_die(h, uc, "unemulated sysreg", insn);
  }
}

static void do_wfi(struct hostbm_hart *h, ucontext_t *uc) {
  /* "scheduler is up" signal: only the boot hart's first wfi counts — it
   * only reaches wfi via the idle task after sched_run; secondaries can
   * wfi earlier during bring-up. */
  if (!__atomic_load_n(&hostbm_guest_idled, __ATOMIC_ACQUIRE) && h->id == 0) {
    __atomic_store_n(&hostbm_guest_idled, 1, __ATOMIC_RELEASE);
    /* input may have arrived while the guest was still booting: raise the
     * console rx irq now that the guest is idling and can take it */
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
  set_pc(uc, get_pc(uc) + 4); /* WFI returns to the next instruction */
  if (irqs_deliverable(h))
    deliver_now(h, uc); /* in_wfi still set: the idle-boundary delivery */
  h->in_wfi = false;
}

static __thread int t_in_trap;
static void sigill_impl(int sig, siginfo_t *si, void *vuc);
static void sigill_handler(int sig, siginfo_t *si, void *vuc) {
  if (t_in_trap) {
    const char m[] = "moos-host: NESTED SIGILL in handler\n";
    write(2, m, sizeof(m) - 1);
    _exit(133);
  }
  t_in_trap = 1;
  sigill_impl(sig, si, vuc);
  t_in_trap = 0;
  trap_guard_fixup((ucontext_t *)vuc);
}

static void sigill_impl(int sig, siginfo_t *si, void *vuc) {
  (void)sig;
  (void)si;
  ucontext_t *uc = (ucontext_t *)vuc;
  struct hostbm_hart *h = tl_hart;
  uint32_t insn = *(uint32_t *)get_pc(uc);
  switch (insn) {
  case 0xd69f03e0: { /* eret: pop the emulated exception state */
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
    h->daif = (spsr >> 6) & 0xfu;
    h->daif <<= 6; /* DAIF field lives at pstate[9:6] */
    if (h->in_exception > 0)
      h->in_exception--; /* clamp: a boot-context eret has no matching entry */
    set_pc(uc, elr);
    set_cpsr(uc, (uint32_t)(spsr & 0xF0000000u));
    if (irqs_deliverable(h))
      deliver_now(h, uc); /* pending irq taken before resuming (may nest) */
    return;
  }
  case 0xd503207f: /* wfi */
  case 0xd503205f: /* wfe */
    do_wfi(h, uc);
    return;
  case 0xd4000002:   /* hvc #0: PSCI */
  case 0xd4000003: { /* smc #0 */
    long r = hostbm_psci(h, (long)get_reg(uc, 0), (long)get_reg(uc, 1),
                         (long)get_reg(uc, 2), (long)get_reg(uc, 3));
    emulate_reg_write(h, uc, 0, (uint64_t)r);
    return;
  }
  default:
    break;
  }
  /* No svc handling: the host kernel owns every SVC instruction and would
   * run it as a host syscall. Guest syscalls are BRK (SIGTRAP, below). */
  if ((insn & 0xFFE0001Fu) == 0xD4200000u) /* brk */
    dump_and_die(h, uc, "brk", insn);
  if ((insn & 0xFFFF0000u) == 0xD5080000u) { /* tlbi/at: host TLB is ours */
    set_pc(uc, get_pc(uc) + 4);
    return;
  }
  if ((insn & 0xFFFF0000u) == 0xD50B0000u) { /* dc: cache ops no-op */
    set_pc(uc, get_pc(uc) + 4);
    return;
  }
  /* DAIFSet/DAIFClr first: they share the MSR class but are not sysregs.
   * encodings (clang): daifset#i = 0xd50340df | i<<8, daifclr#i = 0xd50340ff |
   * i<<8 */
  if ((insn & 0xFFFFF0FFu) == 0xD50340DFu) {
    h->daif |= (uint64_t)((insn >> 8) & 0xf) << 6;
    set_pc(uc, get_pc(uc) + 4);
    return;
  }
  if ((insn & 0xFFFFF0FFu) == 0xD50340FFu) {
    h->daif &= ~((uint64_t)((insn >> 8) & 0xf) << 6);
    set_pc(uc, get_pc(uc) + 4);
    /* unmasking DAIF.I takes a pending irq at once: the guest re-arms its
     * one-shot timer inside the handler, so a tick pended while masked
     * would otherwise never be taken in a compute loop without an eret */
    if (irqs_deliverable(h))
      deliver_now(h, uc);
    return;
  }
  /* msr SPSel, #imm (immediate form, e.g. 0xd50041bf = SPSel #1) */
  if ((insn & 0xFFFFFFC0u) == 0xD5004180u) {
    h->spsel = (insn >> 6) & 3;
    set_pc(uc, get_pc(uc) + 4);
    return;
  }
  if ((insn & 0xFFE00000u) == 0xD5200000u ||
      (insn & 0xFFE00000u) == 0xD5000000u) {
    sysreg_access(h, uc, insn);
    return;
  }
  dump_and_die(h, uc, "unemulated instruction", insn);
}

TRAP_HANDLER(sigsegv)
static void sigsegv_handler_impl(int sig, siginfo_t *si, void *vuc) {
  (void)sig;
  ucontext_t *uc = (ucontext_t *)vuc;
  struct hostbm_hart *h = tl_hart;
  uintptr_t a = (uintptr_t)si->si_addr; /* the faulting address */
  uint32_t insn = *(uint32_t *)get_pc(uc);
  /* unsigned-offset or unscaled ldr/str (int) */
  bool unscaled = (insn & 0x3F000000u) == 0x38000000u;
  if (unscaled || (insn & 0x3F000000u) == 0x39000000u) {
    unsigned size = (insn >> 30) & 3, opc = (insn >> 22) & 3;
    unsigned rt = insn & 0x1f;
    bool store = opc == 0 || opc == 2;
    /* width in BITS: consumers mask with (1<<(width))-1 / compare == 8 for
     * byte accesses, so 1<<size (bytes) must become 8<<size */
    unsigned width = opc == 3 ? 128u : (8u << size);
    if ((a >= 0x08000000u && a < 0x10000000u) ||         /* low device window */
        (a >= 0x4000000000ull && a < 0x4100000000ull)) { /* PCIe ECAM: empty */
      if (store) {
        uint64_t v = get_reg(uc, rt);
        if (width < 64)
          v &= (1ull << width) - 1;
        if (!hostbm_mmio_write(a, width, v))
          dump_and_die(h, uc, "mmio write to unknown device", insn);
      } else {
        uint64_t v = 0;
        if (!hostbm_mmio_read(a, width, &v))
          dump_and_die(h, uc, "mmio read from unknown device", insn);
        if (width < 64)
          v &= (1ull << width) - 1;
        emulate_reg_write(h, uc, rt, v);
        return;
      }
      set_pc(uc, get_pc(uc) + 4);
      return;
    }
    if (a >= hostbm_ram_base && a < hostbm_ram_base + hostbm_ram_size) {
      /* a guest RAM access to a page the host has not mapped: hand the
       * kernel a data abort so its fault path runs (loud, not silent) */
      uint64_t elr = get_pc(uc);
      uint64_t spsr = ((h->daif >> 6) & 0xfu) << 6;
      spsr |= h->cur_el == 0 ? 0 : 0x5;
      h->far = a;
      hostbm_enter_exception(h, uc, h->cur_el == 0 ? 0x600 : 0x200, elr, spsr,
                             0x25u << 26);
      return;
    }
    fprintf(stderr, "moos-host: fault addr=%llx\n", (unsigned long long)a);
    dump_and_die(h, uc, "segv outside RAM/devices", insn);
  }
  dump_and_die(h, uc, "undecodable faulting instruction", insn);
}

TRAP_HANDLER(sigprof)
static void sigprof_handler_impl(int sig, siginfo_t *si, void *vuc) {
  (void)sig;
  (void)si;
  ucontext_t *uc = (ucontext_t *)vuc;
  struct hostbm_hart *h = tl_hart;
  /* timer IRQ (PPI 30) when the emulated timer is enabled */
  if (h->cntp_ctl & 1)
    hostbm_inject_irq(h, HOSTBM_TIMER_PPI, uc); /* inject gates on in_guest */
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
 * instruction on aarch64). Injects the breakpoint exception the guest
 * kernel expects, with ELR at the BRK itself — the guest skips it. */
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
  hostbm_enter_exception(h, uc, 0x600, get_pc(uc), 0, esr);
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
          h ? h->id : 0xffu, sig, si ? si->si_addr : NULL,
          uc ? (unsigned long long)get_pc(uc) : 0, insn);
  abort();
}

void hostbm_install_handlers(void) {
  struct sigaction sa;
  memset(&sa, 0, sizeof(sa));
  /* Mask ALL trap signals inside any trap handler: nested delivery on the
   * same hart thread would run two handlers on one ucontext and corrupt the
   * redirected guest state. Pending signals re-deliver on handler exit. */
  sigemptyset(&sa.sa_mask);
  sigaddset(&sa.sa_mask, SIGILL);
  sigaddset(&sa.sa_mask, SIGSEGV);
  sigaddset(&sa.sa_mask, SIGBUS);
  sigaddset(&sa.sa_mask, SIGPROF);
  sigaddset(&sa.sa_mask, SIGUSR1);
  sigaddset(&sa.sa_mask, SIGFPE);
  sigaddset(&sa.sa_mask, SIGTRAP);
  sa.sa_sigaction = sigill_handler;
  /* SA_ONSTACK: handlers run on the hart's dedicated sigaltstack — the hart
   * thread's sp while running guest code is a guest stack, and a host
   * signal frame pushed there can be clobbered by guest data (corrupt
   * sigreturn). No SA_RESTART: cond waits must see signals. */
  sa.sa_flags = SA_SIGINFO | SA_ONSTACK;
  sigaction(SIGILL, &sa, NULL);
  sa.sa_sigaction = sigsegv_handler;
  sigaction(SIGSEGV, &sa, NULL);
  sigaction(SIGBUS, &sa, NULL); /* same dispatch: unmapped device pages */
  sa.sa_sigaction = sigprof_handler;
  sigaction(SIGPROF, &sa, NULL);
  sa.sa_sigaction = sigusr1_handler;
  sigaction(SIGUSR1, &sa, NULL);
  sa.sa_sigaction = sigfatal_handler;
  sigaction(SIGFPE, &sa, NULL);
  sa.sa_sigaction = sigtrap_handler;
  sigaction(SIGTRAP, &sa, NULL);
}

void hostbm_block_signals(sigset_t *set) {
  sigemptyset(set);
  sigaddset(set, SIGILL);
  sigaddset(set, SIGSEGV);
  sigaddset(set, SIGPROF);
  sigaddset(set, SIGUSR1);
  sigaddset(set, SIGBUS);
  sigaddset(set, SIGFPE);
  sigaddset(set, SIGTRAP);
}
