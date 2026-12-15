/* x86_64 machine glue: GDT/IDT/TSS, LAPIC + IOAPIC, TSC/TSC-deadline
 * timer, per-task 4-level page tables, ACPI poweroff.
 *
 * Interrupt plumbing: IOAPIC gsi g -> vector 0x30+g (edge, ISA), LAPIC
 * timer -> 0x20, int $0x80 -> syscall (IDT dpl 3), virtio-pci MSI-X
 * vectors -> 0x81+. The handler table (trap.c) is keyed by vector. */
#include <stdint.h>

#include "dtb.hh"
#include "hal_arch.hh"
#include "../../hal.hh"
#include "mm.hh"
#include "moosk/moosk.hh"
#include "moosk/alloc.hh"
#include "moosk/string.hh"
#include "printk.hh"
#include "smp.hh"
#include "trap.hh"
#include "trapframe.hh"

/* ---- selectors (match the stub's bootstrap GDT layout) ---- */
#define SEL_CODE32 0x08 /* unused in long mode, placeholder */
#define SEL_KCODE 0x10
#define SEL_KDATA 0x18
#define SEL_UCODE (0x20 | 3)
#define SEL_UDATA (0x28 | 3)
#define SEL_TSS 0x30

/* ---- page-table bits ---- */
#define PTE_P (1UL << 0)
#define PTE_RW (1UL << 1)
#define PTE_US (1UL << 2)
#define PTE_A (1UL << 5)
#define PTE_D (1UL << 6)
#define PTE_PS (1UL << 7)
#define PTE_G (1UL << 8)
#define PTE_NX (1UL << 63)
#define MMU_PA_MASK 0x000FFFFFFFFFF000UL

/* per-task user VA window (pdpt entry 1, 0x40000000-0x7fffffff) */
#define UAREA_BASE 0x40000000UL
#define UAREA_SIZE 0x40000000UL

extern uint64_t boot_pml4[];
extern uint64_t boot_pdpt[];
extern void *idt_stubs[256];

/* ---- GDT + TSS ---- */
/* 64-bit TSS, 0x68 bytes (LTR requires limit >= 0x67). switch.S stores
 * the incoming task's kstack top at tss+4 (RSP0) of THIS cpu's TSS
 * (found via the gs:8 per-cpu slot). */
struct x86_tss {
  uint32_t rsvd0;
  uint64_t rsp[3]; /* RSP0..RSP2 */
  uint64_t rsvd1;
  uint64_t ist[7];
  uint32_t rsvd2;
  uint16_t iopb;
  uint16_t rsvd3;
  uint32_t rsvd4;
} __attribute__((packed));

struct x86_gdt {
  uint64_t null;
  uint64_t code32;         /* 0x08: placeholder, matches the stub GDT */
  uint64_t kcode;          /* 0x10 */
  uint64_t kdata;          /* 0x18 */
  uint64_t ucode;          /* 0x20 */
  uint64_t udata;          /* 0x28 */
  uint64_t tss_lo, tss_hi; /* 0x30 */
};

/* SMP: every cpu has its own GDT (LTR loads a per-cpu descriptor) and
 * its own TSS (RSP0 is per-cpu). Both are asm-visible (start.S,
 * percpu.S): C linkage, unmangled names. */
/* used: referenced from asm only (start.S/percpu.S/switch.S), so LTO
 * must not internalize+drop them */
extern "C" {
struct x86_tss x86_tss[moos::SMP_MAX_CPUS] __attribute__((aligned(8), used));
/* per-cpu slot IA32_GS_BASE points at: gs:0 = this_cpu() (percpu.S),
 * gs:8 = this cpu's TSS (switch.S RSP0 store) */
struct x86_percpu_slot {
  struct per_cpu *pc;
  struct x86_tss *tss;
};
struct x86_percpu_slot x86_gs_slot[moos::SMP_MAX_CPUS] __attribute__((used));
}

namespace moos {
namespace hal {

static const struct x86_gdt gdt_init = {
    .null = 0,
    .code32 = 0x00CF9A000000FFFFUL,
    .kcode = 0x00209A0000000000UL, /* L=1 */
    .kdata = 0x0000920000000000UL,
    .ucode = 0x0020FA0000000000UL, /* L=1, DPL 3 */
    .udata = 0x0000F20000000000UL,
    .tss_lo = 0,
    .tss_hi = 0,
};
/* per-cpu GDT + GDTR (this cpu's copy is indexed by this_cpu()->id) */
static struct x86_gdt gdt[moos::SMP_MAX_CPUS];
static struct {
  uint16_t limit;
  uint64_t base;
} __attribute__((packed)) gdtr[moos::SMP_MAX_CPUS];

static void gdt_load(void) {
  unsigned id = this_cpu()->id;
  struct x86_gdt *g = &gdt[id];
  *g = gdt_init;
  /* TSS descriptor: base = this cpu's TSS, 64-bit sys type */
  uintptr_t base = (uintptr_t)&x86_tss[id];
  uint32_t limit = sizeof(struct x86_tss) - 1;
  g->tss_lo = (uint64_t)(limit & 0xFFFF) | ((uint64_t)(base & 0xFFFFFF) << 16) |
              (0x89ULL << 40) | ((uint64_t)(base >> 24) << 56);
  g->tss_hi = 0;
  gdtr[id].limit = sizeof(struct x86_gdt) - 1;
  gdtr[id].base = (uintptr_t)g;
  __asm__ volatile("lgdt %0" : : "m"(gdtr[id]));
  uint16_t kdata = SEL_KDATA, zero = 0, tss_sel = SEL_TSS;
  __asm__ volatile("mov %0, %%ds\n\tmov %0, %%es\n\tmov %0, %%ss"
                   :
                   : "r"(kdata));
  /* NOT fs/gs: in 64-bit mode a segment load of fs/gs takes the base from
   * the GDT descriptor (base 0 here), which would CLOBBER the per-cpu
   * IA32_GS_BASE MSR that this_cpu() (percpu.S) reads via %gs:0 */
  (void)zero;
  __asm__ volatile("mov %0, %%ax\n\tltr %%ax" : : "r"(tss_sel) : "ax");
}

/* ---- IDT ---- */
/* 64-bit IDT gate (SDM 6.14): offset 16-31 at bytes 6-7, 32-63 at 8-11 */
struct idt_entry {
  uint16_t lo; /* offset bits 0-15 */
  uint16_t sel;
  uint8_t ist;
  uint8_t flags;
  uint16_t mid; /* offset bits 16-31 */
  uint32_t hi;  /* offset bits 32-63 (0: kernel is below 4 GiB) */
  uint32_t rsvd;
};

static struct idt_entry idt[256];
static struct {
  uint16_t limit;
  uint64_t base;
} __attribute__((packed)) idtr;

static void idt_load(void) {
  for (unsigned i = 0; i < 256; i++) {
    uintptr_t h = (uintptr_t)idt_stubs[i];
    idt[i] = (struct idt_entry){
        .lo = (uint16_t)h,
        .sel = SEL_KCODE,
        .ist = 0,
        .flags = (uint8_t)(0x8E | (i == hal::vec_syscall ? 0x60 : 0)),
        .mid = (uint16_t)(h >> 16),
        .hi = 0,
        .rsvd = 0,
    };
  }
  idtr.limit = sizeof(idt) - 1;
  idtr.base = (uintptr_t)&idt;
  __asm__ volatile("lidt %0" : : "m"(idtr));
}

/* ---- LAPIC (xAPIC MMIO) + IOAPIC ---- */
#define LAPIC_BASE 0xFEE00000UL
#define IOAPIC_BASE 0xFEC00000UL

static void lapic_write(uint32_t off, uint32_t v) {
  hal_write32(LAPIC_BASE + off, v);
}

static uint32_t lapic_read(uint32_t off) {
  return hal_read32(LAPIC_BASE + off);
}

/* this cpu's xAPIC id (ID register bits 31:24). QEMU pc assigns APIC
 * ids 0..N-1 in cpu order, so apic id == cpu index (BSP = 0 = cpu 0). */
static uint32_t lapic_id(void) { return lapic_read(0x20) >> 24; }

static void ioapic_write(uint8_t idx, uint32_t v) {
  hal_write32(IOAPIC_BASE, idx);
  hal_write32(IOAPIC_BASE + 0x10, v);
}

/* mask the 8259: everything comes through the IOAPIC/LAPIC */
static void pic_mask(void) {
  hal_out8(0x21, 0xFF);
  hal_out8(0xA1, 0xFF);
}

static void lapic_init(void) {
  lapic_write(0xF0, 0x100 | 0xFF); /* SVR: enable, spurious 0xFF */
  lapic_write(0x80, 0);            /* TPR: accept everything */
  lapic_write(0x350, 1UL << 16);   /* LINT0 masked */
  lapic_write(0x360, 1UL << 16);   /* LINT1 masked */
}

static void lapic_eoi(void) { lapic_write(0xB0, 0); }

/* ---- timer: TSC clocksource + LAPIC TSC-deadline tick ---- */
static uint32_t tsc_hz;

/* calibrate the TSC against the PIT (ch2 + gate 0x61, mode 0): every
 * QEMU machine has it, no ACPI table parsing needed */
static uint32_t tsc_calibrate(void) {
  uint16_t count = 59659;                         /* ~50 ms at 1193182 Hz */
  hal_out8(0x61, (hal_in8(0x61) & ~0x02) | 0x01); /* gate on, spkr off */
  hal_out8(0x43, 0xB0);                           /* ch2, lo/hi, mode 0 */
  hal_out8(0x42, (uint8_t)(count & 0xFF));
  hal_out8(0x42, (uint8_t)(count >> 8));
  uint64_t t0 = hal_rdtsc();
  /* boot-only one-shot (~50 ms, no scheduler yet): OUT2 high when the
   * count expires */
  while (!(hal_in8(0x61) & 0x20))
    ;
  uint64_t t1 = hal_rdtsc();
  hal_out8(0x61, hal_in8(0x61) & ~0x01); /* gate off */
  return (uint32_t)((t1 - t0) * 1193182UL / count);
}

uint64_t timer_now(void) { return hal_rdtsc(); }
uint32_t timer_freq(void) { return tsc_hz; }

/* LAPIC timer one-shot via the initial-count register. TCG x86 has no
 * IA32_TSC_DEADLINE (KVM-only), but the classic counter is modeled at
 * 1 GHz with divide-by-1 (QEMU counts 2^count_shift ns per tick). */
void timer_arm(uint64_t delta) {
  uint64_t ns = delta * 1000000000UL / tsc_hz;
  lapic_write(0x3E0, 0xB);          /* divide config: divide by 1 */
  lapic_write(0x380, (uint32_t)ns); /* initial count (one-shot) */
}

void timer_irq_enable(void) {
  /* LVT timer: vector 0x20, one-shot mode (18:17 = 00b), unmasked */
  lapic_write(0x320, hal::vec_timer);
}

/* ---- boot ---- */

void mmu_init(uintptr_t ram_base, unsigned long ram_size) {
  (void)ram_base;
  (void)ram_size;
  /* the stub's static tables are the kernel root: 1 GiB global leaves
   * over 0..512 GiB, except the first 1 GiB which is walked through
   * boot_pd/boot_pt so the page at VA 0 stays unmapped (a NULL deref must
   * fault); per-task spaces copy them and swap entry 1 */
  printk("moosk: mmu: 4-level, 1:1 enabled\n");
}

void init(void) {
  pic_mask();
  gdt_load();
  idt_load();
  lapic_init(); /* per-cpu: every AP initializes its own LAPIC */
  /* the PIT is a global device: only the boot cpu calibrates the TSC
   * (it runs init() before smp_boot_secondaries starts the APs, so
   * they all see tsc_hz already set; QEMU's virtual TSC is synchronized
   * across vcpus, so one calibration is valid for all) */
  if (!tsc_hz)
    tsc_hz = tsc_calibrate();
}

void irqs_enable(void) { hal_irq_enable(); }

/* vectors: IOAPIC gsis are armed here; MSI-X vectors are armed when the
 * virtio-pci device set them up (nothing to do) */
void irq_enable(uint32_t v) {
  if (v >= hal::vec_ext && v < hal::vec_ext + 24) {
    uint32_t gsi = v - hal::vec_ext;
    /* fixed delivery to cpu0, edge, active-high */
    ioapic_write((uint8_t)(0x10 + 2 * gsi), v);
    ioapic_write((uint8_t)(0x11 + 2 * gsi), 0);
  }
}

uint32_t irq_claim(void) { return 0; }

void irq_complete(uint32_t irq) {
  (void)irq;
  lapic_eoi();
}

/* the dtb carries the IOAPIC gsi; the handler table is keyed by vector */
uint32_t irq_parse(const struct dtb_prop *p) {
  return hal::vec_ext + dtb_prop_u32(p, 0);
}

/* ---- per-task 4-level spaces ----
 * pml4[0] -> per-task pdpt; pdpt[i != 1] = kernel 1 GiB leaves (copied
 * from boot_pdpt); pdpt[1] -> per-task pd covering the user window. */
struct x86_as {
  uint64_t *pml4;
  uint64_t *pdpt;
  uint64_t *pd;
};

static uint64_t *pt_alloc(void) {
  uint64_t *p = (uint64_t *)mm_page_alloc();
  if (p)
    memset(p, 0, 4096);
  return p;
}

void *aspace_create(void) {
  struct x86_as *as = (struct x86_as *)calloc(1, sizeof(*as));
  if (!as)
    return NULL;
  as->pml4 = (uint64_t *)pt_alloc();
  as->pdpt = (uint64_t *)pt_alloc();
  if (!as->pml4 || !as->pdpt) {
    if (as->pml4)
      mm_page_free(as->pml4);
    if (as->pdpt)
      mm_page_free(as->pdpt);
    mm_free(as);
    return NULL;
  }
  /* U on every non-leaf level of the user window (x86 requires it for
   * the whole walk; the 1 GiB kernel leaves stay supervisor-only) */
  as->pml4[0] = ((uintptr_t)as->pdpt & MMU_PA_MASK) | PTE_P | PTE_RW | PTE_US;
  for (unsigned i = 0; i < 512; i++)
    if (i != 1)
      as->pdpt[i] = boot_pdpt[i];
  return as;
}

int aspace_map(void *h, uintptr_t va, uintptr_t pa, unsigned prot) {
  struct x86_as *as = (struct x86_as *)h;
  int rc = mmu_prot_valid(prot);
  if (rc)
    return rc;
  if (!as || va < UAREA_BASE || va >= UAREA_BASE + UAREA_SIZE)
    return MOOSK_EINVAL;
  if ((va | pa) & hal::page_mask)
    return MOOSK_EINVAL;

  if (!as->pd) {
    as->pd = (uint64_t *)pt_alloc();
    if (!as->pd)
      return MOOSK_ENOMEM;
    as->pdpt[1] = ((uintptr_t)as->pd & MMU_PA_MASK) | PTE_P | PTE_RW | PTE_US;
  }
  unsigned pdi = (va >> 21) & 0x1ff;
  unsigned pti = (va >> 12) & 0x1ff;
  uint64_t e = as->pd[pdi];
  uint64_t *pt;
  if (!(e & PTE_P)) {
    pt = (uint64_t *)pt_alloc();
    if (!pt)
      return MOOSK_ENOMEM;
    as->pd[pdi] = ((uintptr_t)pt & MMU_PA_MASK) | PTE_P | PTE_RW | PTE_US;
  } else {
    if (e & PTE_PS)
      return MOOSK_EEXIST;
    pt = (uint64_t *)(e & MMU_PA_MASK);
  }
  if (pt[pti] & PTE_P)
    return MOOSK_EEXIST;
  uint64_t pte = PTE_P | PTE_A | PTE_D | (pa & MMU_PA_MASK);
  if (prot & MMU_PROT_W)
    pte |= PTE_RW;
  if (prot & MMU_PROT_USER)
    pte |= PTE_US;
  if (!(prot & MMU_PROT_X))
    pte |= PTE_NX;
  pt[pti] = pte;
  __asm__ volatile("invlpg (%0)" : : "r"(va) : "memory");
  return 0;
}

/* unmap one 4 KiB user page; *pa_out (optional) receives the physical
 * page so the caller can free it (partial-mmap rollback) */
int aspace_unmap(void *h, uintptr_t va, uintptr_t *pa_out) {
  struct x86_as *as = (struct x86_as *)h;
  if (!as || va < UAREA_BASE || va >= UAREA_BASE + UAREA_SIZE ||
      (va & hal::page_mask))
    return MOOSK_EINVAL;
  if (!as->pd)
    return MOOSK_ENOENT;
  unsigned pdi = (va >> 21) & 0x1ff;
  unsigned pti = (va >> 12) & 0x1ff;
  uint64_t e = as->pd[pdi];
  if (!(e & PTE_P) || (e & PTE_PS))
    return MOOSK_ENOENT;
  uint64_t *pt = (uint64_t *)(e & MMU_PA_MASK);
  uint64_t pte = pt[pti];
  if (!(pte & PTE_P))
    return MOOSK_ENOENT;
  pt[pti] = 0;
  if (pa_out)
    *pa_out = pte & MMU_PA_MASK;
  __asm__ volatile("invlpg (%0)" : : "r"(va) : "memory");
  return 0;
}

void aspace_switch(void *h) {
  struct x86_as *as = (struct x86_as *)h;
  uintptr_t root = as ? (uintptr_t)as->pml4 : (uintptr_t)boot_pml4;
  __asm__ volatile("mov %0, %%cr3" : : "r"(root) : "memory");
}

uintptr_t aspace_root(void *h) {
  struct x86_as *as = (struct x86_as *)h;
  return as ? (uintptr_t)as->pml4 : (uintptr_t)boot_pml4;
}

void aspace_destroy(void *h) {
  struct x86_as *as = (struct x86_as *)h;
  if (!as)
    return;
  if (as->pd) {
    for (unsigned pdi = 0; pdi < 512; pdi++) {
      uint64_t e = as->pd[pdi];
      if (!(e & PTE_P) || (e & PTE_PS))
        continue;
      uint64_t *pt = (uint64_t *)(e & MMU_PA_MASK);
      for (unsigned pti = 0; pti < 512; pti++)
        if ((pt[pti] & PTE_P) && (pt[pti] & PTE_US))
          mm_page_free((void *)(pt[pti] & MMU_PA_MASK));
      mm_page_free(pt);
    }
    mm_page_free(as->pd);
  }
  mm_page_free(as->pdpt);
  mm_page_free(as->pml4);
  mm_free(as);
}

void user_tf_init(struct trapframe *tf, uintptr_t entry, uintptr_t sp,
                  unsigned long a0, unsigned long a1) {
  memset(tf, 0, sizeof(*tf));
  tf->rip = entry;
  tf->cs = SEL_UCODE;
  tf->ss = SEL_UDATA;
  tf->rflags = 0x202; /* IF on */
  tf->rsp = sp;
  tf->gprs[4] = a0; /* rdi = argc */
  tf->gprs[5] = a1; /* rsi = argv */
}

/* ACPI S5 sleep: PM1a_CNT SLP_EN | SLP_TYP(S5=0) << 10. i440fx pm base
 * is 0xb000, q35 0x600 — write both, unmapped port writes are ignored. */
void poweroff(void) {
  hal_out16(0xB004, 0x2000);
  hal_out16(0x604, 0x2000);
  for (;;)
    hal_idle();
}

/* ---- SMP: AP bring-up via INIT-SIPI-SIPI + reschedule IPI ----
 * The BSP copies the AP trampoline (percpu.S) to physical 0x8000 and
 * sends INIT then SIPI (vector 0x08) to each AP's LAPIC. The AP comes
 * up in 16-bit real mode at 0x8000, raises long mode on the boot tables
 * and enters ap_entry64, which parks its per-cpu slot (GS base) and
 * calls smp_secondary_main(cpu). External I/O stays on the boot cpu:
 * irq_enable() above targets IOAPIC destination APIC id 0 and the
 * virtio MSI-X entries target LAPIC address 0xFEE00000 with dest 0. */
extern "C" {
extern char ap_trampoline[], ap_trampoline_end[]; /* percpu.S */
}

#define AP_TRAMPOLINE_PA                                                       \
  0x8000UL /* SIPI vector 0x08; low RAM below 1 MiB,                           \
            * free (allocator starts above the kernel                          \
            * image) and 1:1 mapped in boot_pt */
#define AP_TRAMPOLINE_VEC 0x08
/* LAPIC ICR low (0x300) fields: delivery mode in bits 10:8 (QEMU
 * apic_internal.h: INIT=5, SIPI=6), level assert bit 14, edge trigger,
 * physical destination mode, destination APIC id in ICR high (0x310) */
#define ICR_ASSERT (1UL << 14)
#define ICR_INIT (ICR_ASSERT | (5UL << 8))
#define ICR_SIPI (ICR_ASSERT | (6UL << 8))

static void ipi_send(uint32_t apic_id, uint32_t icr_low) {
  lapic_write(0x310, apic_id << 24); /* ICR high: destination */
  lapic_write(0x300, icr_low);       /* the low write fires the IPI */
}

/* boot-only busy wait on the TSC (the INIT->SIPI gap is architectural,
 * and calibration itself already waits on the PIT) */
static void ap_delay_us(uint64_t us) {
  uint64_t until = hal_rdtsc() + (uint64_t)tsc_hz * us / 1000000UL;
  while (hal_rdtsc() < until)
    ;
}

void mach_smp_boot_secondaries(unsigned ncpus) {
  if (ncpus <= 1)
    return;
  memcpy((void *)AP_TRAMPOLINE_PA, ap_trampoline,
         (size_t)(ap_trampoline_end - ap_trampoline));
  hal_fence_io();
  for (unsigned c = 1; c < ncpus; c++) {
    uint32_t apic = smp_cpu_hart(c); /* == c on QEMU pc (APIC id = cpu idx) */
    ipi_send(apic, ICR_INIT);
    ap_delay_us(1000); /* INIT -> SIPI gap (spec: >= 200 us) */
    ipi_send(apic, ICR_SIPI | AP_TRAMPOLINE_VEC);
    /* one SIPI is enough for QEMU (apic_startup on the first); a
     * second SIPI would RESET an already-running AP, so none */
  }
  pr_info("moosk: smp: sent INIT/SIPI to %u AP(s), lapic id %u\n", ncpus - 1,
          lapic_id());
}

/* reschedule IPI: fixed vector vec_ipi to one AP (physical mode) */
void mach_ipi_resched(unsigned cpu) {
  ipi_send(smp_cpu_hart(cpu), ICR_ASSERT | hal::vec_ipi);
}

} /* namespace hal */
} /* namespace moos */
