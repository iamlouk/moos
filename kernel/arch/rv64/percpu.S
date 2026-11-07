/* Per-cpu helpers (SMP): tp carries &cpus[cpu] while executing kernel
 * code (set in start.S for the boot hart and in smp_secondary_entry for
 * the others; user mode may trash tp, every trap entry re-establishes
 * it from sscratch). sscratch is the MODE SENTINEL: 0 in S-mode,
 * &cpus[cpu] in U-mode (see trap_entry.S). */
    .text
    .balign 4
    .globl this_cpu
/* struct per_cpu *this_cpu(void): the current cpu's struct via tp */
this_cpu:
    mv      a0, tp
    ret

    .balign 4
    .globl smp_secondary_entry
/* SBI HSM hart_start entry: a0 = hartid, a1 = opaque (the CPU INDEX the
 * boot cpu passed as a2; the boot hart may be any hart, e.g. QEMU -smp 2
 * boots on hart 1). per_cpu is 32 bytes: index it, park tp on it,
 * sscratch = 0 (S-mode sentinel), then run smp_secondary_main(cpu_index). */
smp_secondary_entry:
    la      t0, cpus
    slli    t1, a1, 5
    add     t0, t0, t1
    mv      tp, t0
    csrw    sscratch, zero
    /* per-cpu boot stack: several harts may start concurrently */
    la      sp, smp_boot_stacks
    addi    t2, a1, 1
    slli    t2, t2, 13 /* (a1 + 1) * 8192 = this stack's top */
    add     sp, sp, t2
    mv      a0, a1 /* smp_secondary_main(cpu index) */
    call    smp_secondary_main
1:  wfi
    j       1b

    .section .bss, "aw", @nobits
    .balign 16
smp_boot_stacks:
    .skip 8192 * 4
smp_boot_stacks_top:
