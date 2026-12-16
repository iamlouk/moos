/* host-harts.cc — one pthread per emulated hart. Hart 0 enters the kernel at
 * `entry` with x0 = dtb; secondaries are started by the emulated PSCI CPU_ON
 * (hostbm_secondary_start). A timer thread fires SIGPROF (the timer IRQ /
 * timeslice) at each hart's emulated CNTP deadline; a stdin thread feeds the
 * host-console rx fifo and raises its IRQ. No busy-wait anywhere: idle harts
 * block in wfi on a condvar, the timer thread timed-waits, the stdin thread
 * polls. The single-threaded fallback (--no-threads) runs hart 0 on the
 * calling thread with the same signal machinery. */
#if defined(__APPLE__) && defined(__aarch64__)
#define _DARWIN_C_SOURCE
#define _XOPEN_SOURCE 700
#endif

#include <errno.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/mman.h>

#include "host-harts.hh"

struct hostbm_hart hostbm_harts[HOSTBM_MAX_HARTS];
unsigned hostbm_nharts;
int hostbm_stop;
int hostbm_guest_idled;

static uintptr_t g_entry; /* hart 0 entry (load-delta adjusted) */
static const void *g_dtb;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_cv = PTHREAD_COND_INITIALIZER; /* stop / timer / wake */

/* tl_hart lives in host-trap.cc */

static uint64_t now_ns(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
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
  sigset_t set;
  hostbm_block_signals(&set);
  pthread_sigmask(SIG_UNBLOCK, &set, NULL);
  if (h->id == 0) {
    hart_call(g_entry, (uint64_t)(uintptr_t)g_dtb);
  }
  /* secondary: park until PSCI CPU_ON starts us */
  pthread_mutex_lock(&h->mu);
  while (!h->online && !hostbm_stop)
    pthread_cond_wait(&h->cv, &h->mu);
  pthread_mutex_unlock(&h->mu);
  if (hostbm_stop)
    return NULL;
  hart_call(h->entry, h->entry_ctx);
  return NULL;
}

void hostbm_secondary_start(struct hostbm_hart *h, uintptr_t entry,
                            uint64_t ctx) {
  h->entry = entry;
  h->entry_ctx = ctx;
  if (!h->thread_started) {
    h->thread_started = true;
    pthread_create(&h->thread, NULL, hart_main, h);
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
  for (unsigned i = 0; i < hostbm_nharts; i++) {
    pthread_mutex_lock(&hostbm_harts[i].mu);
    hostbm_harts[i].stop = true;
    pthread_cond_broadcast(&hostbm_harts[i].cv);
    pthread_mutex_unlock(&hostbm_harts[i].mu);
  }
}

/* ---- timer thread: fire SIGPROF at each hart's CNTP deadline ---- */
void hostbm_timer_rearm(struct hostbm_hart *h) {
  if ((h->cntp_ctl & 1) && h->cntp_tval)
    h->timer_deadline_ns = now_ns() + h->cntp_tval; /* 1 GHz: ticks == ns */
  else
    h->timer_deadline_ns = 0;
  pthread_mutex_lock(&g_mu);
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
    for (unsigned i = 0; i < hostbm_nharts; i++)
      if (hostbm_harts[i].timer_deadline_ns &&
          (!deadline || hostbm_harts[i].timer_deadline_ns < deadline))
        deadline = hostbm_harts[i].timer_deadline_ns;
    uint64_t now = now_ns();
    if (!deadline || deadline > now) {
      struct timespec ts;
      uint64_t wait = deadline ? deadline : now + 3600ull * 1000000000ull;
      ts.tv_sec = (time_t)(wait / 1000000000ull);
      ts.tv_nsec = (long)(wait % 1000000000ull);
      pthread_cond_timedwait(&g_cv, &g_mu, &ts);
      continue;
    }
    /* expired: fire SIGPROF on the harts whose deadline passed */
    pthread_mutex_unlock(&g_mu);
    for (unsigned i = 0; i < hostbm_nharts; i++) {
      struct hostbm_hart *h = &hostbm_harts[i];
      if (h->timer_deadline_ns && h->timer_deadline_ns <= now &&
          h->thread_started) {
        h->timer_deadline_ns = 0; /* one-shot: the kernel rearms in the irq */
        pthread_kill(h->thread, SIGPROF);
      }
    }
    pthread_mutex_lock(&g_mu);
  }
  pthread_mutex_unlock(&g_mu);
  return NULL;
}

/* ---- x18 trampoline (Darwin zeroes x18 on signal resume) ---- */
uintptr_t hostbm_tramp_base;
void hostbm_tramp_init(void) {
  /* macOS arm64 enforces W^X: executable+writeable memory must be mapped
   * MAP_JIT (mprotect cannot add EXEC to a normal mapping). The page lives
   * outside guest RAM so the guest can never fetch it by accident. */
  hostbm_tramp_base = HOSTBM_TRAMP_BASE;
  void *p = mmap((void *)hostbm_tramp_base, 0x1000,
                 PROT_READ | PROT_WRITE,
                 MAP_FIXED | MAP_PRIVATE | MAP_ANON | MAP_JIT, -1, 0);
  if (p == MAP_FAILED)
    hostbm_tramp_base = 0;
}
uintptr_t hostbm_tramp_addr(unsigned hart) {
  return hostbm_tramp_base + hart * HOSTBM_TRAMP_SIZE;
}
uintptr_t hostbm_tramp_set(struct hostbm_hart *h, uint64_t val, uint64_t ret) {
  uintptr_t t = hostbm_tramp_addr(h->id);
  pthread_jit_write_protect_np(0);
  uint32_t *code = (uint32_t *)t;
  code[0] = 0x58000052u; /* ldr x18, [pc, #8] -> slot at t+8 */
  uintptr_t br = t + 4;
  int64_t off = (int64_t)(ret - br) >> 2;
  code[1] = 0x14000000u | ((uint32_t)off & 0x3ffffffu); /* b ret */
  *(uint64_t *)(t + 8) = val;
  pthread_jit_write_protect_np(1);
  return t;
}

/* ---- stdin thread: feed the host-console rx fifo ---- */
extern void hostbm_console_rx_push(const char *buf, size_t n);

static void *stdin_main(void *arg) {
  (void)arg;
  /* Feed immediately. The guest shell polls the uart FR register, so no rx
   * IRQ is needed; raising the console IRQ mid-boot livelocks the kernel, so
   * push bytes into the fifo only (the IRQ fires once the guest arms it and
   * idles, via hostbm_console_rx_push's raise when armed). */
  for (;;) {
    struct pollfd pfd = {.fd = 0, .events = POLLIN, .revents = 0};
    int rc = poll(&pfd, 1, hostbm_stop ? 0 : -1);
    if (rc <= 0) {
      if (hostbm_stop)
        break;
      continue;
    }
    char buf[256];
    ssize_t n = read(0, buf, sizeof(buf));
    if (n <= 0)
      break; /* EOF on stdin: stop feeding (guest sees no more input) */
    hostbm_console_rx_push(buf, (size_t)n);
  }
  return NULL;
}

/* ---- boot ---- */
int moos_host_bm_boot(uintptr_t entry, const void *dtb, size_t dtb_len,
                      unsigned ncpus, int threaded, const char *share_dir,
                      size_t share_len, int use_9p) {
  (void)dtb_len;
  (void)use_9p;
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
    h->mpidr = i; /* QEMU virt: flat mpidrs */
    h->daif = 0x3c0; /* D,A,I,F masked at entry */
    h->vbar = 0;
    pthread_mutex_init(&h->mu, NULL);
    pthread_cond_init(&h->cv, NULL);
  }

  hostbm_install_handlers();
  hostbm_tramp_init();
  sigset_t set;
  hostbm_block_signals(&set);

  pthread_t timer_thread, stdin_thread;
  pthread_create(&timer_thread, NULL, timer_main, NULL);
  pthread_create(&stdin_thread, NULL, stdin_main, NULL);

  if (threaded) {
    for (unsigned i = 0; i < ncpus; i++) {
      hostbm_harts[i].thread_started = true;
      pthread_create(&hostbm_harts[i].thread, NULL, hart_main,
                     &hostbm_harts[i]);
    }
    /* main thread: block the trap signals, wait for poweroff */
    pthread_sigmask(SIG_BLOCK, &set, NULL);
    pthread_mutex_lock(&g_mu);
    while (!hostbm_stop)
      pthread_cond_wait(&g_cv, &g_mu);
    pthread_mutex_unlock(&g_mu);
    for (unsigned i = 0; i < ncpus; i++)
      if (hostbm_harts[i].thread_started)
        pthread_join(hostbm_harts[i].thread, NULL);
  } else {
    /* single-threaded fallback: hart 0 runs here, signals enabled. Register
     * the calling thread as hart 0's thread so raise_irq/timer can signal
     * it (wakes the wfi condvar via SIGUSR1). */
    hostbm_harts[0].thread = pthread_self();
    hostbm_harts[0].thread_started = true;
    pthread_sigmask(SIG_UNBLOCK, &set, NULL);
    hart_main(&hostbm_harts[0]);
  }
  pthread_join(timer_thread, NULL);
  pthread_join(stdin_thread, NULL);
  return 0;
}
