/* AArch64 EL1 trap entry: vector table + big fat save/restore. */

    .section .text.trap, "ax"
    .balign 0x800
    .globl trap_vectors
trap_vectors:
/* 16 slots, 0x80 apart; kernel runs at EL1 with SP_EL1. */
.macro VEC target
    b       \target
    .rept   31
    nop
    .endr
.endm
    VEC trap_hang     /* 0x000: sync,   cur EL SP0 (unused)  */
    VEC trap_hang     /* 0x080: irq,     cur EL SP0 (unused)  */
    VEC trap_hang     /* 0x100: fiq,     cur EL SP0 (unused)  */
    VEC trap_hang     /* 0x180: serror,  cur EL SP0 (unused)  */
    VEC trap_sync     /* 0x200: sync,    cur EL SP1 (kernel)  */
    VEC trap_irq      /* 0x280: irq,     cur EL SP1 (kernel)  */
    VEC trap_hang     /* 0x300: fiq,     cur EL SP1            */
    VEC trap_hang     /* 0x380: serror,  cur EL SP1            */
    VEC trap_hang     /* 0x400: sync,    lower EL (user, M5)   */
    VEC trap_hang     /* 0x480: irq,     lower EL (user, M5)   */
    VEC trap_hang     /* 0x500: fiq,     lower EL              */
    VEC trap_hang     /* 0x580: serror,  lower EL              */
    VEC trap_hang     /* 0x600: sync,    64-bit lower EL (user) */
    VEC trap_hang     /* 0x680: irq,     64-bit lower EL (user, M5) */
    VEC trap_hang     /* 0x700: fiq,     64-bit lower EL       */
    VEC trap_hang     /* 0x780: serror,  64-bit lower EL       */

/* regs[0..30] = x0..x30, regs[31] = saved sp; frame 256 bytes */
.macro SAVE_REGS
    sub     sp, sp, #256
    stp     x0, x1,   [sp, #0]
    stp     x2, x3,   [sp, #16]
    stp     x4, x5,   [sp, #32]
    stp     x6, x7,   [sp, #48]
    stp     x8, x9,   [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    str     x30,      [sp, #240]
    add     x18, sp, #256
    str     x18,      [sp, #248]
.endm

.macro RESTORE_REGS
    ldr     x30,      [sp, #240]
    ldp     x28, x29, [sp, #224]
    ldp     x26, x27, [sp, #208]
    ldp     x24, x25, [sp, #192]
    ldp     x22, x23, [sp, #176]
    ldp     x20, x21, [sp, #160]
    ldp     x18, x19, [sp, #144]
    ldp     x16, x17, [sp, #128]
    ldp     x14, x15, [sp, #112]
    ldp     x12, x13, [sp, #96]
    ldp     x10, x11, [sp, #80]
    ldp     x8, x9,   [sp, #64]
    ldp     x6, x7,   [sp, #48]
    ldp     x4, x5,   [sp, #32]
    ldp     x2, x3,   [sp, #16]
    ldp     x0, x1,   [sp, #0]
    add     sp, sp, #256
.endm

trap_sync:
    SAVE_REGS
    mov     x0, sp
    bl      trap_sync_dispatch
    RESTORE_REGS
    eret

trap_irq:
    SAVE_REGS
    mov     x0, sp
    bl      trap_irq_dispatch
    RESTORE_REGS
    eret

trap_hang:
    wfi
    b       trap_hang
