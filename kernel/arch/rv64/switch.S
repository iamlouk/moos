/* Task context switch (rv64): callee-saved regs + ra, then the address
 * space. task_switch(&old_sp, new_sp, new_satp, per_cpu, &old->saved):
 * the outgoing context is saved on the outgoing stack while its aspace
 * is still active, THEN satp moves to the incoming space (a2 = full satp
 * word incl. ASID), THEN the incoming context is loaded from the
 * incoming stack — the incoming stack may be a user stack mapped only
 * in the incoming aspace.
 * per_cpu (a3) is validated and sscratch is armed with the S-mode
 * sentinel (0): task_switch runs in S-mode, and the resumed context is
 * either S-mode (sentinel stays 0) or a U-mode return, whose trap exit
 * re-arms sscratch = &cpus[cpu] right before sret (see trap_entry.S).
 * a4 = &old->saved: after the sp store the saved context is complete and
 * the task is pickable on another cpu (sched.cc sets saved=false when a
 * task becomes enqueueable). task_switch may clobber t0-t2/a0-a7. Frame
 * layout (also task_sp_init): [0]=ra, [8..96]=s0..s11, [112..368]=f0..f31,
 * [368]=fcsr, 376 bytes padded to 384 (16-byte aligned). */
    .text
    .balign 4
    .globl task_switch
task_switch:
    addi    sp, sp, -384
    sd      ra, 0(sp)
    sd      s0, 8(sp)
    sd      s1, 16(sp)
    sd      s2, 24(sp)
    sd      s3, 32(sp)
    sd      s4, 40(sp)
    sd      s5, 48(sp)
    sd      s6, 56(sp)
    sd      s7, 64(sp)
    sd      s8, 72(sp)
    sd      s9, 80(sp)
    sd      s10, 88(sp)
    sd      s11, 96(sp)
    /* FP context (mstatus.FS is on kernel-wide): t0-t2 are clobberable */
    fsd     f0, 112(sp)
    fsd     f1, 120(sp)
    fsd     f2, 128(sp)
    fsd     f3, 136(sp)
    fsd     f4, 144(sp)
    fsd     f5, 152(sp)
    fsd     f6, 160(sp)
    fsd     f7, 168(sp)
    fsd     f8, 176(sp)
    fsd     f9, 184(sp)
    fsd     f10, 192(sp)
    fsd     f11, 200(sp)
    fsd     f12, 208(sp)
    fsd     f13, 216(sp)
    fsd     f14, 224(sp)
    fsd     f15, 232(sp)
    fsd     f16, 240(sp)
    fsd     f17, 248(sp)
    fsd     f18, 256(sp)
    fsd     f19, 264(sp)
    fsd     f20, 272(sp)
    fsd     f21, 280(sp)
    fsd     f22, 288(sp)
    fsd     f23, 296(sp)
    fsd     f24, 304(sp)
    fsd     f25, 312(sp)
    fsd     f26, 320(sp)
    fsd     f27, 328(sp)
    fsd     f28, 336(sp)
    fsd     f29, 344(sp)
    fsd     f30, 352(sp)
    fsd     f31, 360(sp)
    csrr    t0, fcsr
    sd      t0, 368(sp)
    sd      sp, 0(a0)
    beqz    a4, 1f /* boot-context callers pass no saved flag */
    fence   rw, w
    li      t2, 1
    sb      t2, 0(a4) /* saved: the context is complete and pickable */
1:
    /* address space switch: the outgoing stack is still mapped for the
     * save above, the incoming stack is only mapped in the incoming
     * aspace, so satp must move before the load. a2 is the FULL satp
     * word (MODE|ASID|root) from aspace_root. No sfence.vma here: kernel
     * leaves are global (PTE_G) and each user space has its own ASID,
     * so the switch itself needs no TLB invalidation (ASID reuse after
     * a wrap is flushed once in aspace_create). */
    csrw    satp, a2
    /* TRAPWIRE (permanent): a3 must be &cpus[i] — a wrong per-cpu pointer
     * here means the caller's per-cpu state is corrupt (the silent SMP
     * wedges). sscratch itself gets the S-mode sentinel, not a3. */
    la      t2, cpus
    bltu    a3, t2, 2f
    addi    t2, t2, 128 /* SMP_MAX_CPUS * sizeof(struct per_cpu) */
    bgeu    a3, t2, 2f
    /* tp = &cpus[cpu] for the cpu we are RESUMING on. A task can be
     * preempted on one cpu and resumed on another, and the trap frame's
     * x4 slot (saved at entry) still holds the OLD cpu's pointer — the
     * trap exit deliberately does not restore x4, so this is the one
     * place that re-establishes it. */
    mv      tp, a3
    csrw    sscratch, zero /* S-mode sentinel (see trap_entry.S) */
    mv      sp, a1
    fld     f0, 112(sp)
    fld     f1, 120(sp)
    fld     f2, 128(sp)
    fld     f3, 136(sp)
    fld     f4, 144(sp)
    fld     f5, 152(sp)
    fld     f6, 160(sp)
    fld     f7, 168(sp)
    fld     f8, 176(sp)
    fld     f9, 184(sp)
    fld     f10, 192(sp)
    fld     f11, 200(sp)
    fld     f12, 208(sp)
    fld     f13, 216(sp)
    fld     f14, 224(sp)
    fld     f15, 232(sp)
    fld     f16, 240(sp)
    fld     f17, 248(sp)
    fld     f18, 256(sp)
    fld     f19, 264(sp)
    fld     f20, 272(sp)
    fld     f21, 280(sp)
    fld     f22, 288(sp)
    fld     f23, 296(sp)
    fld     f24, 304(sp)
    fld     f25, 312(sp)
    fld     f26, 320(sp)
    fld     f27, 328(sp)
    fld     f28, 336(sp)
    fld     f29, 344(sp)
    fld     f30, 352(sp)
    fld     f31, 360(sp)
    ld      t0, 368(sp)
    csrw    fcsr, t0
    ld      ra, 0(sp)
    ld      s0, 8(sp)
    ld      s1, 16(sp)
    ld      s2, 24(sp)
    ld      s3, 32(sp)
    ld      s4, 40(sp)
    ld      s5, 48(sp)
    ld      s6, 56(sp)
    ld      s7, 64(sp)
    ld      s8, 72(sp)
    ld      s9, 80(sp)
    ld      s10, 88(sp)
    ld      s11, 96(sp)
    addi    sp, sp, 384 /* rebalance: the saved sp was pre-decremented */
    ret
2:  /* bad per-cpu pointer: report on the panic stack */
    la      sp, panic_stack_top
    call    trap_bad_percpu /* noreturn, C link */

/* task_sp_init(stack_top, entry) -> fresh-task sp. Frame must match
 * task_switch: [0]=ra, [8..96]=s0..s11, [112..368]=f0..f31, [368]=fcsr. */
    .globl task_sp_init
task_sp_init:
    addi    a0, a0, -384
    andi    a0, a0, -16
    sd      a1, 0(a0)            /* ra = entry */
    sd      zero, 8(a0)
    sd      zero, 16(a0)
    sd      zero, 24(a0)
    sd      zero, 32(a0)
    sd      zero, 40(a0)
    sd      zero, 48(a0)
    sd      zero, 56(a0)
    sd      zero, 64(a0)
    sd      zero, 72(a0)
    sd      zero, 80(a0)
    sd      zero, 88(a0)
    sd      zero, 96(a0)
    /* FP area zeroed (fresh task: fcsr 0 = default rounding) */
    sd      zero, 112(a0)
    sd      zero, 120(a0)
    sd      zero, 128(a0)
    sd      zero, 136(a0)
    sd      zero, 144(a0)
    sd      zero, 152(a0)
    sd      zero, 160(a0)
    sd      zero, 168(a0)
    sd      zero, 176(a0)
    sd      zero, 184(a0)
    sd      zero, 192(a0)
    sd      zero, 200(a0)
    sd      zero, 208(a0)
    sd      zero, 216(a0)
    sd      zero, 224(a0)
    sd      zero, 232(a0)
    sd      zero, 240(a0)
    sd      zero, 248(a0)
    sd      zero, 256(a0)
    sd      zero, 264(a0)
    sd      zero, 272(a0)
    sd      zero, 280(a0)
    sd      zero, 288(a0)
    sd      zero, 296(a0)
    sd      zero, 304(a0)
    sd      zero, 312(a0)
    sd      zero, 320(a0)
    sd      zero, 328(a0)
    sd      zero, 336(a0)
    sd      zero, 344(a0)
    sd      zero, 352(a0)
    sd      zero, 360(a0)
    sd      zero, 368(a0)
    ret
