/* Startup: EL1 entry. QEMU's direct-boot path for ELF kernels jumps
 * here with x0 = 0 (no Linux-style bootloader stub); with -dtb it
 * loads the blob at the RAM base, so fall back to that. */
    .section .text.init
    .balign 16
    .globl _entry
_entry:
    cbz     x0, 1f
    b       2f
1:
    ldr     x0, =0x40000000        /* dtb at RAM base */
2:
    mov     x28, x0                /* dtb */
    msr     daifset, #0xf          /* mask irqs */
    msr     spsel, #1              /* kernel stack = SP_EL1 */
    /* FP/SIMD on before ANY C code: the kernel is built -march=armv8-a+fp
     * and task_switch/trap_entry save/restore q0-q31. hal::init() sets
     * this too, but C code runs before it. */
    mov     x0, #(3 << 20)
    msr     cpacr_el1, x0
    isb
    ldr     x27, =__stack_top
    mov     sp, x27

    /* zero .bss */
    ldr     x0, =__bss_start
    ldr     x1, =__bss_end
1:
    cmp     x0, x1
    b.hs    2f
    str     xzr, [x0], #8
    b       1b
2:
    /* per-cpu register: tpidr_el1 = &cpus[0] (boot cpu). Must be asm:
     * the compiler may sink plain C calls past the first trap. */
    ldr     x0, =cpus
    msr     tpidr_el1, x0
    mov     x0, xzr                /* cpu 0 */
    mov     x1, x28                /* dtb */
    bl      kmain

    /* kmain never returns; idle forever */
3:
    wfi
    b       3b
