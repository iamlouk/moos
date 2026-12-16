/* AArch64 EL1 trap entry: vector table + big fat save/restore.
 * ELR/SPSR go into the frame too: sched_tick may switch tasks inside
 * the handler, and the deferred eret must not see another trap's
 * stale exception state. */

#define PANIC_STACK_SIZE 4096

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
    VEC trap_sync     /* 0x400: sync,    lower EL (AArch32, unused) */
    VEC trap_irq      /* 0x480: irq,     lower EL (user)   */
    VEC trap_hang     /* 0x500: fiq,     lower EL              */
    VEC trap_hang     /* 0x580: serror,  lower EL              */
    VEC trap_sync     /* 0x600: sync,    64-bit lower EL (user) */
    VEC trap_irq      /* 0x680: irq,     64-bit lower EL (user) */
    VEC trap_hang     /* 0x700: fiq,     64-bit lower EL       */
    VEC trap_hang     /* 0x780: serror,  64-bit lower EL       */

/* regs[0..30] = x0..x30, regs[31] = saved sp, [256]=elr, [264]=spsr,
 * [272..784]=q0..q31 (FP/SIMD), [784]=fpcr, [792]=fpsr; 800B.
 * x18 is NOT preserved across traps: the entry sp-guard uses it as scratch
 * before anything is stored (user code must not keep live state in x18).
 * A host OS zeroes x18 at every return to user space, so the guard reads
 * each bound in one instruction and re-checks it after every use.
 * The mrs/msr scratch below is x0 (saved first / restored last) — x18 is
 * unusable for emulated sysreg access on Darwin hosts (the signal ucontext
 * delivers x18 = 0 and resume zeroes it). */
.macro SAVE_REGS sync=1
.if \sync
    /* sp guard BEFORE any sp-relative store: a fault in this prologue
     * (e.g. stp to a corrupt sp) re-enters with elr inside this macro
     * and could never get past the first store — infinite trap loop.
     * Legit kernel stacks always live inside the 1:1 RAM map, so a
     * trapping sp outside kva_lo/hi is corruption: panic on the
     * dedicated stack (the trapping sp may be unusable).
     *
     * x18 is the only register free here (user code must not keep live
     * state in it), and a host OS zeroes x18 whenever it returns to user
     * space — on a syscall return, a signal resume AND on preemption, at
     * any instruction boundary. So each bound is read by ONE pc-relative
     * load (nothing is carried across an instruction) and each compare is
     * followed by a check that the bound survived it: a bound lost to a
     * host return to user space skips the guard instead of faulting or
     * panicking. A wild sp still faults loudly on the host (the runner
     * owns the memory map there) and bare metal never loses x18, so the
     * guard stays exact where it protects against a real trap loop. */
    .globl  trap_sp_guard_begin
trap_sp_guard_begin:
    ldr     x18, kva_lo        /* one insn: R_AARCH64_LD_PREL_LO19 */
    cbz     x18, 2f
    cmp     sp, x18
    cbz     x18, 2f            /* zeroed between the load and the compare */
    b.lo    8f
    ldr     x18, kva_hi
    cbz     x18, 2f
    cmp     sp, x18
    cbz     x18, 2f
    b.hs    8f
    b       2f
8:  mov     x1, sp            /* trapping sp for the panic message */
    adr     x0, panic_stack
    add     sp, x0, PANIC_STACK_SIZE
    mov     x0, x1
    bl      trap_loop_panic
2:
    .globl  trap_sp_guard_end
trap_sp_guard_end:
.endif
    sub     sp, sp, #800
    stp     x0, x1,   [sp, #0]
.if \sync
    /* trap-loop guard: a fault whose elr lies inside the trap-handler
     * code means the handler itself is faulting — panic, don't loop.
     * Interrupts skip the check: they may legally arrive while handler
     * code runs (mm_lock re-enables irqs so allocations can sleep).
     * x0/x1 are saved above and free as scratch. */
    mrs     x0, elr_el1
    adr     x1, trap_handlers_begin
    cmp     x0, x1
    b.lo    2f
    adr     x1, trap_handlers_end
    cmp     x0, x1
    b.hs    2f
    mov     x0, sp            /* sp is valid here (the guard above ran) */
    bl      trap_loop_panic
2:
.endif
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
    /* saved-sp slot: the USER sp for a trap from EL0 (it lives in
     * SP_EL0, a per-HART register that task_switch does not touch), the
     * kernel sp for a trap from EL1. Storing the kernel sp for an EL0
     * trap lost the user sp entirely: a user task resumed on a hart
     * that had never run it eret'd with SP_EL0 == 0 and its next
     * stack access faulted (far 0x10, elr = the instruction after the
     * svc). Keeping it in the frame makes it part of the task context,
     * which is what the scheduler actually switches. */
    /* mrs scratch: x0 (saved above), NOT x18 — x18 is the Darwin platform
     * register: zeroed on every signal resume, so a host-emulated
     * "mrs x18, sysreg" would read back 0 on a host-OS runner. */
    mrs     x0, spsr_el1
    and     x0, x0, #0xf
    cbnz    x0, 3f
    mrs     x0, sp_el0
    b       4f
3:  add     x0, sp, #800
4:  str     x0,       [sp, #248]
    mrs     x0, elr_el1
    str     x0,       [sp, #256]
    mrs     x0, spsr_el1
    str     x0,       [sp, #264]
    /* FP/SIMD state: saved unconditionally (CPACR_EL1.FPEN is on
     * kernel-wide) so the C handler may use q0-q31 freely; restored by
     * RESTORE_REGS. x18 is saved above, free as scratch. */
    stp     q0, q1,   [sp, #272]
    stp     q2, q3,   [sp, #304]
    stp     q4, q5,   [sp, #336]
    stp     q6, q7,   [sp, #368]
    stp     q8, q9,   [sp, #400]
    stp     q10, q11, [sp, #432]
    stp     q12, q13, [sp, #464]
    stp     q14, q15, [sp, #496]
    stp     q16, q17, [sp, #528]
    stp     q18, q19, [sp, #560]
    stp     q20, q21, [sp, #592]
    stp     q22, q23, [sp, #624]
    stp     q24, q25, [sp, #656]
    stp     q26, q27, [sp, #688]
    stp     q28, q29, [sp, #720]
    stp     q30, q31, [sp, #752]
    mrs     x0, fpcr
    str     x0,       [sp, #784]
    mrs     x0, fpsr
    str     x0,       [sp, #792]
.endm

.macro RESTORE_REGS
    /* msr scratch: x0 (restored from the frame by the final ldp), NOT x18 —
     * Darwin delivers x18 = 0 in the signal ucontext, so an emulated
     * "msr reg, x18" would write 0 on a host-OS runner. */
    ldr     x0,       [sp, #256]
    msr     elr_el1, x0
    ldr     x0,       [sp, #264]
    msr     spsr_el1, x0
    /* returning to EL0: restore the user sp from the frame (see
     * SAVE_REGS). x0 is scratch until the ldp below reloads it. */
    and     x0, x0, #0xf
    cbnz    x0, 5f
    ldr     x0,       [sp, #248]
    msr     sp_el0, x0
5:  /* FP/SIMD restore: x0 is scratch until the ldp below reloads it */
    ldr     x0,       [sp, #784]
    msr     fpcr, x0
    ldr     x0,       [sp, #792]
    msr     fpsr, x0
    ldp     q0, q1,   [sp, #272]
    ldp     q2, q3,   [sp, #304]
    ldp     q4, q5,   [sp, #336]
    ldp     q6, q7,   [sp, #368]
    ldp     q8, q9,   [sp, #400]
    ldp     q10, q11, [sp, #432]
    ldp     q12, q13, [sp, #464]
    ldp     q14, q15, [sp, #496]
    ldp     q16, q17, [sp, #528]
    ldp     q18, q19, [sp, #560]
    ldp     q20, q21, [sp, #592]
    ldp     q22, q23, [sp, #624]
    ldp     q24, q25, [sp, #656]
    ldp     q26, q27, [sp, #688]
    ldp     q28, q29, [sp, #720]
    ldp     q30, q31, [sp, #752]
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
    add     sp, sp, #800
.endm

    .globl trap_handlers_begin
trap_handlers_begin:
trap_sync:
    SAVE_REGS 1
    mov     x0, sp
    bl      trap_sync_dispatch
    b       restore_and_eret

trap_irq:
    SAVE_REGS 0
    mov     x0, sp
    bl      trap_irq_dispatch
    b       restore_and_eret

/* First entry to EL0: x0 = trapframe built by the loader. SP_EL0, ELR
 * and SPSR all come from the frame (RESTORE_REGS handles SP_EL0 for an
 * EL0 return). */
    .globl user_ret
user_ret:
    mov     sp, x0
    b       restore_and_eret

restore_and_eret:
    RESTORE_REGS
    eret

trap_hang:
    wfi
    b       trap_hang

    .globl trap_handlers_end
trap_handlers_end:

/* dedicated stack for trap_loop_panic: the trapping sp may be garbage
 * (the very bug the entry guard catches), so the panic path must not
 * reuse it */
    .section .bss,"aw",@nobits
    .balign 16
    .globl panic_stack
panic_stack:
    .skip PANIC_STACK_SIZE
