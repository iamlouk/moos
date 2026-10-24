/* Task context switch (arm64): x19-x30 callee-saved.
 * task_switch(&old_sp, new_sp) swaps stacks; task_sp_init builds the
 * fresh-task frame so the first switch "returns" into entry. */
    .text
    .balign 4
    .globl task_switch
task_switch:
    stp     x29, x30, [sp, #-96]!
    stp     x27, x28, [sp, #16]
    stp     x25, x26, [sp, #32]
    stp     x23, x24, [sp, #48]
    stp     x21, x22, [sp, #64]
    stp     x19, x20, [sp, #80]
    mov     x17, sp
    str     x17, [x0]
    mov     sp, x1
    ldp     x19, x20, [sp, #80]
    ldp     x21, x22, [sp, #64]
    ldp     x23, x24, [sp, #48]
    ldp     x25, x26, [sp, #32]
    ldp     x27, x28, [sp, #16]
    ldp     x29, x30, [sp], #96
    ret

/* task_sp_init(stack_top, entry) -> fresh-task sp.
 * Frame must match task_switch: [0]=x29, [8]=x30 (lr = entry). */
    .globl task_sp_init
task_sp_init:
    sub     x0, x0, #96
    and     x0, x0, #-16
    str     xzr, [x0, #0]        /* x29 */
    str     x1, [x0, #8]        /* x30 = entry */
    stp     xzr, xzr, [x0, #16]
    stp     xzr, xzr, [x0, #32]
    stp     xzr, xzr, [x0, #48]
    stp     xzr, xzr, [x0, #64]
    stp     xzr, xzr, [x0, #80]
    ret
