/* host-machine.cc — the host "machine" layer for the hosted moosk core:
 * hal (aspace = host mmaps at the user VA, irqs = a depth counter, timer =
 * host monotonic clock), one cpu, mm page allocator over host mmap, the
 * buddy-allocator arena provider, earlycon on host stderr, and the
 * platform_* dtb view. Single-threaded and cooperative: no real interrupts,
 * no scheduler preemption — the runner drives tasks explicitly. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <fcntl.h>
#include <sys/mman.h>

#include "config.hh"
#include "dtb.hh"
#include "hal.hh"
#include "moosk/alloc.hh"
#include "moosk/moosk.hh"
#include "host-glue.hh"
#include "mm.hh"
#include "platform.hh"
#include "printk.hh"
#include "smp.hh"
#include "time.hh"
#include "trap.hh"

namespace moos {
namespace hal {

unsigned host_irq_depth = 0;

void init(void) {}
void mmu_init(uintptr_t ram_base, unsigned long ram_size) {
  (void)ram_base;
  (void)ram_size;
}

/* host address space: tracks every mapped user page so aspace_destroy can
 * munmap it and host_finish_exec can flip its X pages; pa == va identity
 * throughout. The track arrays GROW (a fixed cap used to silently drop
 * pages past it — aspace_destroy then leaked them and host_finish_exec
 * left X pages RW, violating W^X) */
struct host_aspace {
  moosk::buf<uintptr_t> pages;
  moosk::buf<unsigned> prots;
};

void *aspace_create(void) { return new host_aspace; }

static unsigned host_prot(unsigned prot) {
  unsigned p = PROT_READ;
  if (prot & MMU_PROT_W)
    p |= PROT_WRITE;
  if (prot & MMU_PROT_X)
    p |= PROT_EXEC;
  return p;
}

int aspace_map(void *as, uintptr_t va, uintptr_t pa, unsigned prot) {
  /* hosted identity: the page pointer IS the user VA (see host_map_page);
   * this entry is only reached on the non-hosted path — keep it correct
   * anyway by mmap-ing va and copying pa in */
  (void)as;
  void *v = mmap((void *)va, page_size, host_prot(prot),
                 MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  if (v == MAP_FAILED)
    return MOOSK_ENOMEM;
  if (pa && pa != va)
    memcpy((void *)va, (const void *)pa, page_size);
  return 0;
}

void *host_map_page(void *as, uintptr_t va, unsigned prot) {
  /* map RW even for text: the loader writes segment content through the
   * page after mapping (on real hardware via the physical alias; on the
   * host pa==va, so the page must be writable). host_finish_exec flips
   * X pages to R|X once the load is done (macOS enforces W^X) */
  void *v = mmap((void *)va, page_size, PROT_READ | PROT_WRITE,
                 MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  if (v == MAP_FAILED)
    return NULL;
  struct host_aspace *h = (struct host_aspace *)as;
  if (h) {
    h->pages.push(va);
    h->prots.push(prot);
  }
  return v;
}

void host_finish_exec(void *as) {
  struct host_aspace *h = (struct host_aspace *)as;
  if (!h)
    return;
  for (unsigned i = 0; i < h->pages.size(); i++)
    if (h->prots[i] & MMU_PROT_X)
      mprotect((void *)h->pages[i], page_size, PROT_READ | PROT_EXEC);
}

/* per-guest-load base delta: the hosted user window is 768 MiB
 * [0x100000000000, +0x30000000); each ELF load gets a randomized 2 MiB-
 * aligned delta below 256 MiB, so a load (segments + stack + mmap area)
 * always stays inside the host-mappable high range and distinct loads
 * never share a page */
#define HOST_LOAD_DELTA_ALIGN 0x200000UL /* 2 MiB */
#define HOST_LOAD_DELTA_MAX 0x10000000UL /* 256 MiB */
uint64_t host_next_load_delta(void) {
  uint64_t r = 0;
  static uint64_t fallback;
  int fd = open("/dev/urandom", O_RDONLY);
  if (fd >= 0) {
    ssize_t n = read(fd, &r, sizeof(r));
    close(fd);
    if (n != (ssize_t)sizeof(r))
      r = 0;
  }
  if (!r)
    r = ++fallback; /* no entropy source: a distinct counter still works */
  return (r % (HOST_LOAD_DELTA_MAX / HOST_LOAD_DELTA_ALIGN)) *
         HOST_LOAD_DELTA_ALIGN;
}

int mmu_kprotect(uintptr_t pa, size_t len, unsigned prot) {
  return mprotect((void *)pa, len, host_prot(prot)) ? MOOSK_EIO : 0;
}

void aspace_switch(void *as) { (void)as; }
uintptr_t aspace_root(void *as) { return (uintptr_t)as; }

int aspace_unmap(void *as, uintptr_t va, uintptr_t *pa_out) {
  (void)as;
  if (pa_out)
    *pa_out = va;
  munmap((void *)va, page_size);
  return 0;
}

void aspace_destroy(void *as) {
  struct host_aspace *h = (struct host_aspace *)as;
  if (!h)
    return;
  for (unsigned i = 0; i < h->pages.size(); i++)
    munmap((void *)h->pages[i], page_size);
  delete h; /* runs the buf dtors */
}

void user_tf_init(struct trapframe *tf, uintptr_t entry, uintptr_t sp,
                  unsigned long a0, unsigned long a1) {
  tf->entry = entry;
  tf->sp = sp;
  tf->argc = a0;
  tf->argv = a1;
}
void user_ret(struct trapframe *tf) {
  (void)tf;
  __builtin_trap(); /* the hosted core never returns to a guest via traps */
}

void irqs_enable(void) {}
void irq_enable(uint32_t irq) { (void)irq; }
uint32_t irq_claim(void) { return 0xffffffffu; }
void irq_complete(uint32_t irq) { (void)irq; }
uint32_t irq_parse(const struct dtb_prop *p) { return dtb_prop_u32(p, 0); }

uint64_t timer_now(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (uint64_t)ts.tv_sec * 1000000000ul + (uint64_t)ts.tv_nsec;
}
uint32_t timer_freq(void) { return 1000000000u; }
void timer_arm(uint64_t delta) { (void)delta; }
void timer_irq_enable(void) {}
void poweroff(void) { exit(0); }

void mach_smp_boot_secondaries(unsigned ncpus) { (void)ncpus; }
void mach_ipi_resched(unsigned cpu) { (void)cpu; }

} /* namespace hal */

/* ---- one cpu ---- */
extern "C" struct per_cpu cpus[SMP_MAX_CPUS] =
    {}; /* C++ has no tentative defs */
extern "C" struct per_cpu *this_cpu(void) { return &cpus[0]; }

void smp_init_count(unsigned boot_hart) {
  (void)boot_hart;
  cpus[0].id = 0;
  cpus[0].hartid = 0;
  (void)
      cpus; /* the table is asm-visible on real arches; host keeps it C-side */
}
void smp_boot_secondaries(void) {}
extern "C" void smp_secondary_main(unsigned cpu) {
  (void)cpu;
  __builtin_trap();
}
unsigned smp_ncpus(void) { return 1; }
unsigned smp_cpu_hart(unsigned cpu) { return cpu; }
bool smp_cpu_online(unsigned cpu) { return cpu == 0; }
void smp_cpu_set_online(unsigned cpu) { (void)cpu; }

/* ---- trap plumbing stubs ---- */
void trap_irq_register(uint32_t irq, trap_irq_fn fn) {
  (void)irq;
  (void)fn;
}
void trap_irq_handle(void) {}
void trap_irq_run(uint32_t key) { (void)key; }
void trap_irqs_enable(void) {}
bool trap_in_irq(void) { return false; }
void trap_entry_check(void) {}
extern "C" void trap_bad_percpu(void) { __builtin_trap(); }

/* ---- time ---- */
void time_init(void) {}
uint64_t time_uptime_ms(void) { return hal::timer_now() / 1000000ul; }

/* ---- mm: pages over host mmap, the buddy heap over arena provider ---- */
void mm_add_reserved(uintptr_t start, size_t len) {
  (void)start;
  (void)len;
}
void mm_page_init(uintptr_t ram_base, size_t ram_size) {
  (void)ram_base;
  (void)ram_size;
}
void *mm_page_alloc(void) {
  void *p = mmap(NULL, hal::page_size, PROT_READ | PROT_WRITE,
                 MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  return p == MAP_FAILED ? NULL : p;
}
void mm_page_free(void *page) {
  if (page)
    munmap(page, hal::page_size);
}
void *mm_pages_alloc_contig(size_t n) {
  void *p = mmap(NULL, n * hal::page_size, PROT_READ | PROT_WRITE,
                 MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  return p == MAP_FAILED ? NULL : p;
}
/* fake free-page count for the hosted mm layer (nothing consults it) */
#define HOST_MM_FREE_PAGES (1u << 20)
unsigned long mm_free_pages(void) { return HOST_MM_FREE_PAGES; }
void *mm_alloc(size_t size, size_t align) {
  return moosk_alloc_aligned(size, align);
}
void mm_free(void *p) { free(p); }

} /* namespace moos */

/* ---- buddy arena provider: 1 MiB pow2 arenas from host mmap ----
 * (global scope: declared that way in moosk/alloc.hh) */
bool moosk_arena_provider(struct moosk_arena *out, size_t min_size) {
  size_t size = 1u << 20;
  while (size < min_size)
    size <<= 1;
  void *p = mmap(NULL, size, PROT_READ | PROT_WRITE,
                 MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  if (p == MAP_FAILED)
    return false;
  out->base = p;
  out->size = size;
  return true;
}
void moosk_alloc_may_alloc_check(void) {
  /* hosted: allocation with "irqs disabled" is legal (single-threaded), the
   * kernel's sched_lock inversion rules do not apply — no check */
}

/* spinlock tripwire hooks (global scope, overriding the weak defaults in
 * alloc.cc): one host cpu, and violations panic via the hosted printk */
const void *moosk_spinlock_owner(void) { return moos::this_cpu(); }
void moosk_lock_violation(const char *what, const void *lock) {
  moos::panic("spinlock %p: %s (host)\n", lock, what);
}

namespace moos {

/* ---- earlycon: host stderr (the panic path) ---- */
void earlycon_init(const struct dtb_node *root) { (void)root; }
void arch_earlycon_init(void) {}
void earlycon_puts(moosk::strref s) {
  ssize_t rc = write(2, s.data(), s.size());
  (void)rc;
}

/* ---- platform: dtb view, no devices ---- */
const struct uart_ops *platform_uart_ops = NULL; /* set by host_console_init */
uintptr_t platform_uart_base = 0;
uint32_t platform_uart_irq = 0;
uint32_t platform_uart_clock = 0;
uintptr_t platform_ram_base = 0x100000000ul;
size_t platform_ram_size = 128u << 20;
unsigned platform_ncpus = 1;
unsigned platform_nvirtio = 0;
moosk::strref platform_model = "moos,host";

void platform_init(const struct dtb_node *root) {
  if (!root)
    return;
  if (const dtb_prop *p = dtb_get_prop(root, "model"))
    platform_model = dtb_prop_str(p);
  if (const dtb_node *mem = dtb_get_child(root, "memory")) {
    if (const dtb_prop *reg = dtb_get_prop(mem, "reg")) {
      platform_ram_base = dtb_prop_u64(reg, 0);
      platform_ram_size = dtb_prop_u64(reg, 1);
    }
  }
  platform_ncpus = 0;
  /* count cpu@ children */
  if (const dtb_node *cpus_node = dtb_get_child(root, "cpus"))
    for (const dtb_node *c = cpus_node->child; c; c = c->sibling)
      if (c->name.starts_with("cpu@"))
        platform_ncpus++;
  if (!platform_ncpus)
    platform_ncpus = 1;
}

/* ---- runtime config registry: empty on the host ---- */
namespace cfg {
static const struct rt_entry empty_table[] = {
    {moosk::strref(), moosk::strref(), moosk::strref(), 0, nullptr, 0, 0, 0}};
const struct rt_entry *rt_first(void) { return empty_table; }
const struct rt_entry *rt_end(void) { return empty_table; }
int rt_set(moosk::strref sec_dot_name, moosk::strref value) {
  (void)sec_dot_name;
  (void)value;
  return MOOSK_ENOENT;
}
long rt_get(moosk::strref sec_dot_name, char *out, size_t cap) {
  (void)sec_dot_name;
  (void)out;
  (void)cap;
  return MOOSK_ENOENT;
}
} /* namespace cfg */

} /* namespace moos */
