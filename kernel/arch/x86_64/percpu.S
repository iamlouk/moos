/* Per-cpu state (SMP) — x86_64.
 *
 * The per-cpu pointer lives at %gs:0: IA32_GS_BASE (MSR 0xC0000101) is
 * set to &x86_gs_slot[cpu], and x86_gs_slot[cpu].pc = &cpus[cpu]. User
 * code never touches GS (freestanding user ELFs, FSGSBASE off), so the
 * kernel per-cpu base stays valid across user execution and no swapgs
 * dance is needed at trap entry. gs:8 holds this cpu's TSS pointer
 * (switch.S stores RSP0 there).
 *
 * AP bring-up: the BSP copies ap_trampoline to physical 0x8000 and sends
 * INIT + SIPI (vector 0x08) to each AP's LAPIC. The AP starts in 16-bit
 * real mode at 0x8000, goes through 32-bit protected mode (same sequence
 * as the boot stub in start.S) into long mode on the boot identity
 * tables, and lands in ap_entry64, which reads its own LAPIC ID (= its
 * cpu index on QEMU pc: APIC ids are assigned 0..N-1 in cpu order),
 * parks the per-cpu slot, and calls smp_secondary_main(cpu).
 *
 * The trampoline blob is linked at its kernel VMA but EXECUTED from the
 * 0x8000 copy, so references to data inside the blob are spelled
 * (sym - ap_trampoline) with the blob's runtime base 0x8000 added where
 * a linear address is needed (the GDTR base, the first far jump). The
 * final far jump to ap_entry64 uses its absolute kernel VMA (the original
 * image copy is identity-mapped and still present). */
#define MSR_GS_BASE 0xC0000101
#define AP_TRAMPOLINE_PA 0x8000
/* must match SMP_MAX_CPUS (smp.hh) and sizeof(struct per_cpu) (32) */
#define SMP_MAX_CPUS 4
#define PER_CPU_STRIDE 32

    .text
    .balign 16
    .globl this_cpu
/* struct per_cpu *this_cpu(void): gs:0 */
this_cpu:
    mov   %gs:0, %rax
    ret

/* ---- AP trampoline (copied to physical 0x8000, SIPI vector 0x08) ---- */
    .section .text.trampoline, "ax"
    .code16
    .balign 16
    .globl ap_trampoline
ap_trampoline:
    cli
    cld
    movw  %cs, %ax            /* CS = 0x0800 (SIPI vector 8 << 8) */
    movw  %ax, %ds
    movw  %ax, %es
    movw  %ax, %ss
    xorw  %ax, %ax
    movw  %ax, %fs
    movw  %ax, %gs
    /* fast A20 gate (port 0x92 bit 1) */
    inb   $0x92, %al
    orb   $0x02, %al
    outb  %al, $0x92
    lgdt  [ap_gdt_desc - ap_trampoline]
    /* enter 32-bit protected mode (paging still off), like the stub */
    movl  %cr0, %eax
    orl   $1, %eax            /* PE */
    movl  %eax, %cr0
    ljmpl $0x08, $(ap_protected - ap_trampoline + AP_TRAMPOLINE_PA)

    .code32
ap_protected:
    movw  $0x18, %ax
    movw  %ax, %ds
    movw  %ax, %es
    movw  %ax, %ss
    movw  %ax, %fs
    movw  %ax, %gs
    /* CR4: PAE | PGE | OSFXSR — fxsave/fxrstor in task_switch/trap_entry
     * #UD without the SSE bits (same set the boot stub raises) */
    movl  %cr4, %eax
    orl   $0x2A0, %eax
    movl  %eax, %cr4
    /* CR0: clear TS so FP is usable */
    movl  %cr0, %eax
    andl  $~8, %eax
    movl  %eax, %cr0
    /* CR3 = boot tables (identity map, kernel is below 4 GiB) */
    movl  $boot_pml4, %eax
    movl  %eax, %cr3
    /* EFER: LME | NXE */
    movl  $0xC0000080, %ecx
    rdmsr
    orl   $0x900, %eax
    wrmsr
    /* CR0: PG | PE -> long mode */
    movl  %cr0, %eax
    orl   $0x80000001, %eax
    movl  %eax, %cr0
    ljmpl $0x10, $ap_entry64

    .balign 8
ap_gdt:
    .quad 0
    .quad 0x00CF9A000000FFFF   /* 0x08: 32-bit code, base 0, limit 4 GiB */
    .quad 0x00AF9A000000FFFF   /* 0x10: 64-bit code, base 0, limit 4 GiB */
    .quad 0x00CF92000000FFFF   /* 0x18: data,       base 0, limit 4 GiB */
ap_gdt_end:
ap_gdt_desc:
    .word ap_gdt_end - ap_gdt - 1
    .long ap_gdt - ap_trampoline + AP_TRAMPOLINE_PA /* linear base */
    .globl ap_trampoline_end
ap_trampoline_end:

/* ---- 64-bit AP entry (runs from the kernel image copy) ---- */
    .section .text.trampoline, "ax"
    .code64
    .balign 16
    .globl ap_entry64
ap_entry64:
    movw  $0x18, %ax
    movw  %ax, %ds
    movw  %ax, %es
    movw  %ax, %ss
    xorw  %ax, %ax
    movw  %ax, %fs
    movw  %ax, %gs
    /* our cpu index = our LAPIC ID (ID register bits 31:24; QEMU pc
     * assigns APIC ids 0..N-1 in cpu order, BSP = 0 = cpu 0) */
    movl  $0xFEE00020, %edi   /* LAPIC_BASE + 0x20 (ID) */
    movl  (%rdi), %eax
    shrl  $24, %eax           /* eax = cpu index */
    cmpl  $SMP_MAX_CPUS, %eax
    jae   2f                  /* more APs than we have slots: park */
    movl  %eax, %r8d          /* keep the cpu index in r8d */
    /* x86_gs_slot[cpu] = { &cpus[cpu], &x86_tss[cpu] } */
    movl  %r8d, %ecx
    shll  $4, %ecx            /* sizeof(struct x86_percpu_slot) = 16 */
    lea   x86_gs_slot(%rip), %rdx
    addq  %rcx, %rdx          /* rdx = &x86_gs_slot[cpu] */
    movl  %r8d, %ecx
    shll  $5, %ecx            /* PER_CPU_STRIDE */
    lea   cpus(%rip), %rsi
    addq  %rcx, %rsi          /* rsi = &cpus[cpu] */
    movq  %rsi, (%rdx)
    movl  %r8d, %eax
    movl  $0x68, %ecx         /* sizeof(struct x86_tss) */
    imull %ecx, %eax          /* eax = cpu * sizeof(tss) */
    lea   x86_tss(%rip), %rsi
    addq  %rax, %rsi          /* rsi = &x86_tss[cpu] */
    movq  %rsi, 8(%rdx)       /* slot->tss */
    /* IA32_GS_BASE = &x86_gs_slot[cpu] */
    movl  $MSR_GS_BASE, %ecx
    movq  %rdx, %rax
    xorl  %edx, %edx
    wrmsr
    /* per-cpu boot stack: smp_boot_stacks + (cpu + 1) * 8192 */
    lea   smp_boot_stacks(%rip), %rsp
    movl  %r8d, %eax
    incl  %eax
    shll  $13, %eax           /* (cpu + 1) * 8192 */
    addq  %rax, %rsp
    movl  %r8d, %edi
    call  smp_secondary_main /* C: never returns */
2:  cli
    hlt
    jmp   2b

/* per-cpu boot stacks for the APs (the boot cpu uses __stack_top) */
    .section .bss, "aw", @nobits
    .balign 16
    .globl smp_boot_stacks
smp_boot_stacks:
    .skip 8192 * SMP_MAX_CPUS
