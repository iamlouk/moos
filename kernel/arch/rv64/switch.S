/* Task context switch (rv64): callee-saved regs + ra, then the address
 * space. task_switch(&old_sp, new_sp, new_root, new_kstack_top): the
 * outgoing context is saved on the outgoing stack while its aspace is
 * still active, THEN satp moves to the incoming root table, THEN the
 * incoming context is loaded from the incoming stack — the incoming
 * stack may be a user stack mapped only in the incoming aspace.
 * new_kstack_top re-arms sscratch: whenever we execute in S-mode it
 * must hold the current task's kernel stack top (U-mode trap entry
 * swaps it against the user sp).
 * task_switch may clobber t0-t2/a0-a7. Frame layout (also task_sp_init):
 * [0]=ra, [8..96]=s0..s11, 112 bytes, 16-aligned. */
    .text
    .balign 4
    .globl task_switch
task_switch:
    addi    sp, sp, -112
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
    sd      sp, 0(a0)
    /* address space switch: the outgoing stack is still mapped for the
     * save above, the incoming stack is only mapped in the incoming
     * aspace, so satp must move before the load */
    srli    t0, a2, 12
    li      t1, 0x8000000000000000 /* satp MODE=Sv39 */
    or      t0, t0, t1
    csrw    satp, t0
    sfence.vma zero, zero
    csrw    sscratch, a3
    mv      sp, a1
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
    addi    sp, sp, 112 /* rebalance: the saved sp was pre-decremented */
    ret

/* task_sp_init(stack_top, entry) -> fresh-task sp. Frame must match
 * task_switch: [0]=ra, [8..96]=s0..s11. */
    .globl task_sp_init
task_sp_init:
    addi    a0, a0, -112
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
    ret
