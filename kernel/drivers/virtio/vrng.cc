/* virtio-rng (device id 4): the device fills posted writable buffers with
 * host entropy. One request virtqueue. Buffers are posted lazily (only when
 * the pool has room and a reader is waiting), NOT reposted in the isr —
 * reposting on completion makes the device complete instantly again and
 * re-assert the level irq forever (interrupt storm, starves everything).
 * The isr only drains completions into the pool ring and wakes readers. */
#include <stdbool.h>
#include <stdint.h>

#include "config.hh"
#include "drivers/rxring.hh"
#include "drivers/virtio/virtio.hh"
#include "hal.hh"
#include "moosk/moosk.hh" /* moosk::spinlock */
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "trap.hh"
#include "util.hh"

namespace moos {
namespace hal {
namespace virtio_rng {

#define VIRTIO_DEVID_RNG 4

#define RNG_BUFS cfg::rng_bufs      /* posted buffers max */
#define RNG_BUFSZ cfg::rng_buf_size /* bytes per buffer */
#define RNG_POOL cfg::rng_pool      /* entropy pool ring capacity */

#define RNG_SHELL_DEFAULT 16 /* bytes when the `rng` cmd gets no arg */
#define RNG_SHELL_MAX 256    /* cap on the cmd's n (one line of hex output) */

static struct virtio::virtio_dev dev;
static struct virtio::virtqueue q;
static struct virtio::virtio_loc loc;
static bool ready;

static uint8_t bufs[RNG_BUFS][RNG_BUFSZ] __attribute__((aligned(8)));
static volatile char poolbuf[RNG_POOL];
static struct rxring pool;
static struct waitq wq; /* readers waiting for pool bytes */
/* pool/freestk/nfree are shared between the ISR and task context — and with
 * BKL-free guest host-calls (WASI random_get) multiple task contexts can
 * now run vrng_read concurrently. spinlock, never held across a wait. */
static moosk::spinlock pool_lock;
static uint8_t freestk[RNG_BUFS] MOOSK_GUARDED_BY(pool_lock); /* free ids */
static unsigned nfree MOOSK_GUARDED_BY(pool_lock);    /* free buffer count */
static uint64_t total_in MOOSK_GUARDED_BY(pool_lock); /* lifetime entropy */

static bool pool_has(void *ctx) {
  (void)ctx;
  return pool.pending();
}

static unsigned pool_space(void) {
  unsigned used = pool.head >= pool.tail ? pool.head - pool.tail
                                         : pool.cap - (pool.tail - pool.head);
  return pool.cap - used - 1; /* keep one slot free (ring convention) */
}

/* post one free buffer to the device (call with pool_lock held) */
static void post_one(void) MOOSK_REQUIRES(&pool_lock) {
  if (!nfree || pool_space() < RNG_BUFSZ)
    return;
  unsigned id = freestk[--nfree];
  q.desc[id].addr = (uintptr_t)bufs[id];
  q.desc[id].len = RNG_BUFSZ;
  q.desc[id].flags = VQ_DESC_F_WRITE;
  q.desc[id].next = 0;
  hal_fence_io();
  q.avail->ring[q.avail->idx % q.size] = (uint16_t)id;
  volatile uint16_t *idx = &q.avail->idx;
  *idx = *idx + 1;
  hal_fence_io();
  virtio::virtio_notify(&q);
}

/* device irq: ack FIRST (level-triggered line, see vserial), then drain
 * completed buffers into the pool. Never repost here (see file header). */
static void vrng_isr(void) {
  if (!dev.trans->int_ack(&dev, 1))
    return;
  { /* irqs are off in the ISR */
    moosk::guard<moosk::spinlock> g(&pool_lock);
    while (q.used->idx != q.last_used) {
      volatile struct virtio::virtq_used_elem *e =
          &q.used->ring[q.last_used % q.size];
      uint32_t id = e->id, n = e->len;
      q.last_used++;
      if (id < RNG_BUFS) {
        for (uint32_t i = 0; i < n; i++)
          pool.push((char)bufs[id][i]);
        total_in += n;
        freestk[nfree++] = (uint8_t)id; /* buffer free again */
      }
    }
  }
  sched_wake_all(&wq);
}

/* read len bytes of entropy; blocks (task ctx) until pooled */
void vrng_read(uint8_t *out, uint32_t len) {
  while (len) {
    /* keep the device fed + pop atomically vs the ISR: irqs off so the
     * ISR on this hart cannot deadlock on pool_lock */
    hal_irq_disable();
    bool pending;
    uint8_t byte;
    {
      moosk::guard<moosk::spinlock> g(&pool_lock);
      while (nfree && pool_space() >= RNG_BUFSZ)
        post_one();
      pending = pool.pending();
      byte = pending ? (uint8_t)pool.pop() : 0;
    }
    hal_irq_enable();
    if (!pending) {
      if (sched_may_block()) {
        hal_irq_disable();
        sched_wait_until(&wq, pool_has, nullptr);
        hal_irq_enable();
      } else {
        while (!pool.pending())
          hal_idle(); /* boot ctx: bounded poll */
      }
      continue;
    }
    *out++ = byte;
    len--;
  }
}

bool vrng_available(void) { return ready; }

SHELL_CMD("rng", "read n random bytes from virtio-rng (hex)",
          [](struct console *con, int argc, const moosk::strref *argv) {
            uint32_t n = RNG_SHELL_DEFAULT;
            if (argc > 1)
              u32_parse(argv[1], &n);
            if (!n)
              n = RNG_SHELL_DEFAULT;
            if (n > RNG_SHELL_MAX)
              n = RNG_SHELL_MAX;
            uint8_t b[RNG_SHELL_MAX];
            if (!ready) {
              sh_printf(con, "moosk: rng: no virtio-rng device\n");
              return 0;
            }
            vrng_read(b, n);
            /* spinlock with irqs off: the isr takes pool_lock too */
            hal_irq_disable();
            uint64_t ti;
            {
              moosk::guard<moosk::spinlock> g(&pool_lock);
              ti = total_in;
            }
            hal_irq_enable();
            /* one tx region for the whole line: emitting it as one
             * sh_printf per byte let another hart's line land inside it */
            {
              moosk::guard<sleep_lock> g(&con->tx);
              sh_printf_locked(con, "moosk: rng %u bytes:", n);
              for (uint32_t i = 0; i < n; i++)
                sh_printf_locked(con, " %02x", b[i]);
              sh_printf_locked(con, " (total %lu)\n", (unsigned long)ti);
            }
            return 0;
          });

/* boot probe: single-threaded pre-scheduler context, irq not enabled
 * until ready=true, so the unguarded freestk/pool setup below is safe */
int vrng_init(void) MOOSK_NO_TSA {
  if (ready)
    return 0;
  if (virtio::virtio_find(VIRTIO_DEVID_RNG, &loc))
    return -1;
  if (virtio::virtio_dev_init(&dev, &loc, VIRTIO_F_VERSION_1))
    return -1;
  if (virtio::virtio_queue_init(&dev, 0, &q, RNG_BUFS))
    return -1;
  pool.init(poolbuf, RNG_POOL);
  for (unsigned i = 0; i < RNG_BUFS; i++)
    freestk[nfree++] = (uint8_t)i;
  /* ready BEFORE the irq can fire: the device fills posted buffers
   * immediately, so an ISR hitting ready==false would ack and drop the
   * first completions (level line: no re-raise) */
  ready = true;
  trap_irq_register(loc.irq, vrng_isr);
  irq_enable(loc.irq);
  /* initial fill: post everything while the pool is empty */
  while (nfree && pool_space() >= RNG_BUFSZ)
    post_one();
  return 0;
}

} /* namespace virtio_rng */
} /* namespace hal */
} /* namespace moos */
