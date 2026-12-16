/* host-harts.cc — one pthread per emulated hart. Hart 0 enters the kernel at
 * `entry` with x0 = dtb; secondaries come from the emulated PSCI CPU_ON. A
 * timer thread fires SIGPROF at each hart's CNTP deadline, a stdin thread
 * feeds the console rx fifo. Nothing busy-waits: idle harts block in wfi on a
 * condvar, the timer thread timed-waits, stdin polls. --no-threads runs hart 0
 * on the calling thread with the same signal machinery. */
#if defined(__APPLE__) && defined(__aarch64__)
#define _DARWIN_C_SOURCE
#define _XOPEN_SOURCE 700
#endif

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include "host-harts.hh"

struct hostbm_hart hostbm_harts[HOSTBM_MAX_HARTS];
unsigned hostbm_nharts;
int hostbm_stop;
int hostbm_guest_idled; /* accessed via __atomic_* (cross-thread handshake) */
uintptr_t hostbm_guard_lo, hostbm_guard_hi;

static uintptr_t g_entry; /* hart 0 entry (load-delta adjusted) */
static const void *g_dtb;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_cv = PTHREAD_COND_INITIALIZER; /* stop / timer / wake */
/* self-pipe: wakes the stdin thread, which blocks in poll(2) and cannot see
 * hostbm_stop (a run whose stdin never closes hung here after poweroff) */
static int g_wake_rd = -1, g_wake_wr = -1;

static void die(const char *what, int err) {
  fprintf(stderr, "moos-host: %s: %s\n", what, strerror(err));
  abort();
}

/* every thread and signal stack the runner needs at boot is mandatory: a
 * silent failure degrades into a hang (no ticks, no stdin, no trap stack) */
static void check_pthread(int rc, const char *what) { /* rc IS the errno */
  if (rc != 0)
    die(what, rc);
}
static void check_sys(int rc, const char *what) { /* -1 + errno */
  if (rc == -1)
    die(what, errno);
}

static uint64_t now_ns(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

/* pthread_cond_timedwait takes an ABSOLUTE deadline on the condvar's clock
 * (CLOCK_REALTIME), while the timer deadlines are CLOCK_MONOTONIC: handing it
 * `now_ns() + wait` made every wait expire instantly, so the timer thread
 * busy-spun on g_mu and starved the harts' rearm path. */
static void deadline_after(uint64_t wait_ns, struct timespec *ts) {
  struct timespec rt;
  clock_gettime(CLOCK_REALTIME, &rt);
  uint64_t nsec = (uint64_t)rt.tv_nsec + wait_ns;
  ts->tv_sec = rt.tv_sec + (time_t)(nsec / 1000000000ull);
  ts->tv_nsec = (long)(nsec % 1000000000ull);
}

/* call into the guest with x0 = arg0 (the kernel never returns) */
static void hart_call(uintptr_t entry, uint64_t arg0) {
  register uint64_t r0 __asm__("x0") = arg0;
  __asm__ volatile("blr %1"
                   : "+r"(r0)
                   : "r"(entry)
                   : "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9",
                     "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17",
                     "memory", "cc"); /* x18 is reserved on Darwin arm64 */
  __builtin_unreachable();
}

static void *hart_main(void *arg) {
  struct hostbm_hart *h = (struct hostbm_hart *)arg;
  hostbm_set_tl(h);
  /* trap handlers run on a dedicated host stack, never on the guest stack */
  stack_t ss;
  ss.ss_size = HOSTBM_SIGSTACK_SIZE;
  ss.ss_sp = malloc(ss.ss_size);
  ss.ss_flags = 0;
  if (!ss.ss_sp)
    die("signal stack malloc failed", ENOMEM);
  h->sigstack = ss.ss_sp;
  check_sys(sigaltstack(&ss, NULL), "sigaltstack failed");
  sigset_t set;
  hostbm_block_signals(&set);
  pthread_sigmask(SIG_UNBLOCK, &set, NULL);
  if (h->id == 0) {
    h->in_guest = true;
    hart_call(g_entry, (uint64_t)(uintptr_t)g_dtb);
  }
  /* secondary: park until PSCI CPU_ON starts us. in_guest stays false while
   * parked, so a trap signal here only pends the irq and never redirects a
   * host context into the guest */
  pthread_mutex_lock(&h->mu);
  while (!h->online && !hostbm_stop)
    pthread_cond_wait(&h->cv, &h->mu);
  pthread_mutex_unlock(&h->mu);
  if (hostbm_stop)
    return NULL;
  h->in_guest = true;
  hart_call(h->entry, h->entry_ctx);
  return NULL;
}

void hostbm_secondary_start(struct hostbm_hart *h, uintptr_t entry,
                            uint64_t ctx) {
  h->entry = entry;
  h->entry_ctx = ctx;
  if (!h->thread_started) {
    h->thread_started = true;
    check_pthread(pthread_create(&h->thread, NULL, hart_main, h),
                  "hart pthread_create failed");
  }
  pthread_mutex_lock(&h->mu);
  h->online = true;
  pthread_cond_signal(&h->cv);
  pthread_mutex_unlock(&h->mu);
}

extern "C" void moos_host_bm_raise_irq(unsigned hart, uint32_t intid) {
  if (hart < hostbm_nharts)
    hostbm_inject_irq(&hostbm_harts[hart], intid, NULL);
}

void hostbm_wake_all(void) {
  pthread_mutex_lock(&g_mu);
  pthread_cond_broadcast(&g_cv);
  pthread_mutex_unlock(&g_mu);
  /* a stdin thread blocked on a full rx fifo waits on its own condvar, and
   * nothing drains that fifo once the guest is gone: release it here or the
   * join below never returns (an endless stdin writer wedged every run) */
  hostbm_console_rx_wake();
  if (g_wake_wr >= 0) {
    char b = 1;
    ssize_t rc =
        write(g_wake_wr, &b, 1); /* non-blocking: a full pipe is fine */
    (void)rc;
  }
  hostbm_console_rx_wake(); /* a stdin thread waiting for fifo room */
  for (unsigned i = 0; i < hostbm_nharts; i++) {
    pthread_mutex_lock(&hostbm_harts[i].mu);
    hostbm_harts[i].stop = true;
    pthread_cond_broadcast(&hostbm_harts[i].cv);
    pthread_mutex_unlock(&hostbm_harts[i].mu);
  }
  hostbm_console_rx_wake();
}

void hostbm_timer_rearm(struct hostbm_hart *h) {
  /* absolute CNTPCT deadline, 0 = disarmed: the timer thread consumes it, so
   * both sides go through __atomic_* (a plain store raced the expiry scan) */
  uint64_t deadline = 0;
  if ((h->cntp_ctl & 1) && h->cntp_tval)
    deadline = now_ns() + h->cntp_tval; /* 1 GHz: ticks == ns */
  /* A disarm needs no wakeup: the timer thread re-scans at the deadline it
   * already holds, and an unarmed hart has no tick to deliver. */
  if (!deadline) {
    __atomic_store_n(&h->timer_deadline_ns, 0, __ATOMIC_RELEASE);
    return;
  }
  /* Publish AND wake under g_mu: a store outside the lock could land after
   * the timer thread's scan but before its wait, so its wakeup was lost and
   * the tick slipped by a whole idle period. */
  pthread_mutex_lock(&g_mu);
  __atomic_store_n(&h->timer_deadline_ns, deadline, __ATOMIC_RELEASE);
  pthread_cond_broadcast(&g_cv); /* wake the timer thread to recompute */
  pthread_mutex_unlock(&g_mu);
}

static void *timer_main(void *arg) {
  (void)arg;
  pthread_mutex_lock(&g_mu);
  for (;;) {
    if (hostbm_stop)
      break;
    uint64_t deadline = 0;
    for (unsigned i = 0; i < hostbm_nharts; i++) {
      uint64_t d =
          __atomic_load_n(&hostbm_harts[i].timer_deadline_ns, __ATOMIC_ACQUIRE);
      if (d && (!deadline || d < deadline))
        deadline = d;
    }
    uint64_t now = now_ns();
    if (!deadline || deadline > now) {
      /* unconditional waits are woken by hostbm_timer_rearm/hostbm_stop */
      static constexpr uint64_t IDLE_WAIT_NS = 3600ull * 1000000000ull;
      uint64_t wait = deadline ? deadline - now : IDLE_WAIT_NS;
      struct timespec ts;
      deadline_after(wait, &ts);
      pthread_cond_timedwait(&g_cv, &g_mu, &ts);
      continue;
    }
    /* expired: pend the timer PPI on the harts whose deadline passed (the
     * pend wakes a wfi-blocked hart via the condvar; SIGPROF alone could
     * not — it is masked inside the trap handler that runs the wfi wait) */
    pthread_mutex_unlock(&g_mu);
    for (unsigned i = 0; i < hostbm_nharts; i++) {
      struct hostbm_hart *h = &hostbm_harts[i];
      /* a deadline is only ever published by a started hart */
      uint64_t seen = __atomic_load_n(&h->timer_deadline_ns, __ATOMIC_ACQUIRE);
      if (!seen || seen > now)
        continue;
      /* one-shot: disarm only the deadline we saw expire — a plain store
       * here threw away a rearm the guest had just programmed, and with
       * nothing left to re-arm it the hart lost its tick for good */
      uint64_t expected = seen;
      if (!__atomic_compare_exchange_n(&h->timer_deadline_ns, &expected, 0,
                                       false, __ATOMIC_ACQ_REL,
                                       __ATOMIC_ACQUIRE))
        continue;
      hostbm_inject_irq(h, HOSTBM_TIMER_PPI, NULL);
    }
    pthread_mutex_lock(&g_mu);
  }
  pthread_mutex_unlock(&g_mu);
  return NULL;
}

static void *stdin_main(void *arg) {
  (void)arg;
  /* The guest shell polls the uart FR register, so plain bytes in the fifo
   * are read without an irq; the irq is raised by the push itself once the
   * guest is idling (raising it mid-boot livelocks the kernel). */
  for (;;) {
    struct pollfd pfd[2] = {{.fd = 0, .events = POLLIN, .revents = 0},
                            {.fd = g_wake_rd, .events = POLLIN, .revents = 0}};
    int rc = poll(pfd, g_wake_rd >= 0 ? 2 : 1, -1);
    if (rc < 0) {
      if (errno == EINTR)
        continue;
      die("stdin poll failed", errno);
    }
    if (pfd[1].revents)
      break; /* guest powered off: nothing left to feed */
    char buf[HOSTBM_STDIN_CHUNK];
    ssize_t n = read(0, buf, sizeof(buf));
    if (n <= 0)
      break; /* EOF on stdin: the guest sees no more input */
    hostbm_console_rx_push(buf, (size_t)n);
  }
  return NULL;
}

void moos_host_bm_boot(uintptr_t entry, const void *dtb, size_t dtb_len,
                       unsigned ncpus, int threaded, const char *share_dir,
                       size_t share_len, int use_9p, uintptr_t guard_lo,
                       uintptr_t guard_hi) {
  (void)dtb_len;
  /* always on: the guard bounds decide whether a resumed guest is re-entered
   * or trusted, so a kernel image without them (or with nonsense) must not
   * boot at all — the alternative is silent x18 corruption in ~1% of runs */
  if (!guard_lo || guard_hi <= guard_lo ||
      guard_hi - guard_lo > HOSTBM_GUARD_MAX || guard_lo < hostbm_ram_base ||
      guard_hi > hostbm_ram_base + HOSTBM_RAM_SIZE) {
    fprintf(stderr,
            "moos-host: bad trap-entry sp guard [%#lx, %#lx) (ram %#lx+%#lx)\n",
            (unsigned long)guard_lo, (unsigned long)guard_hi,
            (unsigned long)hostbm_ram_base, (unsigned long)HOSTBM_RAM_SIZE);
    abort();
  }
  hostbm_guard_lo = guard_lo;
  hostbm_guard_hi = guard_hi;
  if (use_9p)
    hostbm_virtio_init(); /* the DTB then has the virtio-mmio 9p node */
  if (ncpus > HOSTBM_MAX_HARTS)
    ncpus = HOSTBM_MAX_HARTS;
  if (!threaded)
    ncpus = 1; /* single-threaded fallback: one hart on the calling thread */
  hostbm_nharts = ncpus;
  g_entry = entry;
  g_dtb = dtb;
  if (share_len >= HOSTBM_SHARE_MAX)
    share_len = HOSTBM_SHARE_MAX - 1;
  memcpy(hostbm_share, share_dir, share_len);
  hostbm_share[share_len] = 0;

  for (unsigned i = 0; i < ncpus; i++) {
    struct hostbm_hart *h = &hostbm_harts[i];
    memset(h, 0, sizeof(*h));
    h->id = i;
    h->mpidr = i;    /* QEMU virt: flat mpidrs */
    h->cur_el = 1;   /* the kernel boots at EL1 (user tasks eret to EL0) */
    h->daif = 0x3c0; /* D,A,I,F masked at entry */
    pthread_mutex_init(&h->mu, NULL);
    pthread_cond_init(&h->cv, NULL);
  }

  hostbm_install_handlers();
  int pipe_fds[2];
  int prc = pipe(pipe_fds);
  if (prc == 0) {
    g_wake_rd = pipe_fds[0];
    g_wake_wr = pipe_fds[1];
    (void)fcntl(g_wake_wr, F_SETFL, O_NONBLOCK);
  } else {
    fprintf(stderr,
            "moos-host: no self-pipe (%s): a held-open stdin will "
            "hang the run after poweroff\n",
            strerror(prc));
  }
  sigset_t set;
  hostbm_block_signals(&set);

  pthread_t timer_thread, stdin_thread;
  check_pthread(pthread_create(&timer_thread, NULL, timer_main, NULL),
                "timer pthread_create failed");
  check_pthread(pthread_create(&stdin_thread, NULL, stdin_main, NULL),
                "stdin pthread_create failed");

  if (threaded) {
    for (unsigned i = 0; i < ncpus; i++) {
      hostbm_harts[i].thread_started = true;
      check_pthread(pthread_create(&hostbm_harts[i].thread, NULL, hart_main,
                                   &hostbm_harts[i]),
                    "hart pthread_create failed");
    }
    /* main thread: block the trap signals, wait for poweroff */
    pthread_sigmask(SIG_BLOCK, &set, NULL);
    pthread_mutex_lock(&g_mu);
    while (!hostbm_stop)
      pthread_cond_wait(&g_cv, &g_mu);
    pthread_mutex_unlock(&g_mu);
    for (unsigned i = 0; i < ncpus; i++)
      pthread_join(hostbm_harts[i].thread, NULL);
  } else {
    /* single-threaded fallback: hart 0 runs here, signals enabled. Register
     * the calling thread as hart 0's thread so raise_irq/timer can signal it
     * (that wakes the wfi condvar). */
    hostbm_harts[0].thread = pthread_self();
    hostbm_harts[0].thread_started = true;
    pthread_sigmask(SIG_UNBLOCK, &set, NULL);
    hart_main(&hostbm_harts[0]);
  }
  pthread_join(timer_thread, NULL);
  pthread_join(stdin_thread, NULL);
}
