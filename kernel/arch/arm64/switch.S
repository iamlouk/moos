/* Task context switch (aarch64): callee-saved regs + lr, then the
 * address space. task_switch(&old_sp, new_sp, new_root, per_cpu,
 * &old->saved): the outgoing context is saved on the outgoing stack
 * while its aspace is still active, THEN ttbr0 moves to the incoming
 * root table, THEN the incoming context is loaded from the incoming
 * stack — the incoming stack may be a user stack mapped only in the
 * incoming aspace. x4 = &old->saved: set true once the context is
 * complete (SMP: sched.cc clears it when the task is enqueued).
 * task_switch may clobber x0-x17. Frame layout (also task_sp_init):
 * [0]=x29, [8]=x30, [16..88]=x19..x28, [96..608]=q0..q31 (FP/SIMD),
 * [608]=fpcr, [616]=fpsr, 624 bytes. */
    .text
    .balign 4
    .globl task_switch
task_switch:
    sub     sp, sp, #624
    stp     x29, x30, [sp, #0]
    stp     x27, x28, [sp, #16]
    stp     x25, x26, [sp, #32]
    stp     x23, x24, [sp, #48]
    stp     x21, x22, [sp, #64]
    stp     x19, x20, [sp, #80]
    mov     x17, sp
    str     x17, [x0]
    /* FP/SIMD context (CPACR_EL1.FPEN is on kernel-wide): x17 clobberable */
    stp     q0, q1,   [sp, #96]
    stp     q2, q3,   [sp, #128]
    stp     q4, q5,   [sp, #160]
    stp     q6, q7,   [sp, #192]
    stp     q8, q9,   [sp, #224]
    stp     q10, q11, [sp, #256]
    stp     q12, q13, [sp, #288]
    stp     q14, q15, [sp, #320]
    stp     q16, q17, [sp, #352]
    stp     q18, q19, [sp, #384]
    stp     q20, q21, [sp, #416]
    stp     q22, q23, [sp, #448]
    stp     q24, q25, [sp, #480]
    stp     q26, q27, [sp, #512]
    stp     q28, q29, [sp, #544]
    stp     q30, q31, [sp, #576]
    mrs     x17, fpcr
    str     x17, [sp, #608]
    mrs     x17, fpsr
    str     x17, [sp, #616]
    /* saved flag LAST: only once the whole frame (incl. FP) is stored is
     * the context complete and pickable on another cpu */
    cbz     x4, 1f /* boot-context callers pass no saved flag */
    dmb     ish
    mov     w17, #1
    strb    w17, [x4]
1:
    /* address space switch: the outgoing stack is still mapped for the
     * save above, the incoming stack is only mapped in the incoming
     * aspace, so ttbr0 must move before the load. Apple hvf (M-series)
     * keeps serving stale non-leaf TLB/walk-cache entries across a
     * TTBR0_EL1 change, so the whole EL1 TLB must go with the root;
     * kernel<->kernel switches (same root) skip the flush. All aspaces
     * share ASID 0 for now (per-task ASIDs are a later optimization). */
    mrs     x0, ttbr0_el1
    cmp     x0, x2
    b.eq    2f
    msr     ttbr0_el1, x2
    isb
    tlbi    vmalle1
    dsb     ish
    isb
2:
    mov     sp, x1
    ldp     q0, q1,   [sp, #96]
    ldp     q2, q3,   [sp, #128]
    ldp     q4, q5,   [sp, #160]
    ldp     q6, q7,   [sp, #192]
    ldp     q8, q9,   [sp, #224]
    ldp     q10, q11, [sp, #256]
    ldp     q12, q13, [sp, #288]
    ldp     q14, q15, [sp, #320]
    ldp     q16, q17, [sp, #352]
    ldp     q18, q19, [sp, #384]
    ldp     q20, q21, [sp, #416]
    ldp     q22, q23, [sp, #448]
    ldp     q24, q25, [sp, #480]
    ldp     q26, q27, [sp, #512]
    ldp     q28, q29, [sp, #544]
    ldp     q30, q31, [sp, #576]
    ldr     x17, [sp, #608]
    msr     fpcr, x17
    ldr     x17, [sp, #616]
    msr     fpsr, x17
    ldp     x19, x20, [sp, #80]
    ldp     x21, x22, [sp, #64]
    ldp     x23, x24, [sp, #48]
    ldp     x25, x26, [sp, #32]
    ldp     x27, x28, [sp, #16]
    ldp     x29, x30, [sp]
    add     sp, sp, #624
    ret

/* task_sp_init(stack_top, entry) -> fresh-task sp.
 * Frame must match task_switch: [0]=x29, [8]=x30 (lr = entry),
 * [16..88]=x19..x28, [96..608]=q0..q31, [608]=fpcr, [616]=fpsr. */
    .globl task_sp_init
task_sp_init:
    sub     x0, x0, #624
    and     x0, x0, #-16
    /* zero the whole frame except ra: 78 qwords (624 bytes) */
    mov     x2, x0
    mov     x3, #78
1:  str     xzr, [x2], #8
    subs    x3, x3, #1
    b.ne    1b
    str     x1, [x0, #8]         /* x30 = entry */
    ret
