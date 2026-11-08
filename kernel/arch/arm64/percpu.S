/* Per-cpu helpers (SMP): tpidr_el1 carries &cpus[cpu] while executing
 * kernel code (set in start.S for the boot cpu and in
 * smp_secondary_entry for the others). tpidr_el1 is kernel-only — user
 * TLS uses tpidr_el0 — so user code cannot trash the per-cpu pointer,
 * and no -ffixed-xN is needed (unlike rv64's x4/tp). */
    .text
    .balign 4
    .globl this_cpu
/* struct per_cpu *this_cpu(void): the current cpu's struct via tpidr_el1 */
this_cpu:
    mrs     x0, tpidr_el1
    ret

    .balign 4
    .globl smp_secondary_entry
/* PSCI CPU_ON entry: x0 = context_id (the CPU INDEX the boot cpu passed
 * as the PSCI context_id). per_cpu is 32 bytes: index it, park
 * tpidr_el1 on it, give the hart its own boot stack, enable the MMU
 * (PSCI starts secondaries with MMU/caches off — atomics need Normal
 * memory, so the MMU must come on before any spinlock), then run
 * smp_secondary_main(cpu_index). */
smp_secondary_entry:
    msr     daifset, #0xf          /* mask irqs */
    msr     spsel, #1              /* kernel stack = SP_EL1 */
    mov     x3, #(3 << 20)         /* FP/SIMD on before any C code (see _entry) */
    msr     cpacr_el1, x3
    isb
    ldr     x1, =smp_boot_stacks
    add     x2, x0, #1
    lsl     x2, x2, #13            /* (index + 1) * 8192 = this stack top */
    add     sp, x1, x2
    ldr     x1, =cpus
    lsl     x2, x0, #5             /* index * sizeof(struct per_cpu) = 32 */
    add     x1, x1, x2
    msr     tpidr_el1, x1
    bl      smp_secondary_mmu_init /* C: TTBR0/TCR/MAIR/SCTLR for this hart */
    bl      smp_secondary_main     /* C: GIC + idle task + scheduler */
1:  wfi
    b       1b

    .section .bss, "aw", @nobits
    .balign 16
smp_boot_stacks:
    .skip 8192 * 4
smp_boot_stacks_top:
