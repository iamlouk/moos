/* Task context switch (x86_64): callee-saved regs + ra, then CR3, then
 * the TSS RSP0, then the incoming context.
 * task_switch(&old_sp, new_sp, new_root, per_cpu, &old->saved):
 *   rdi = &old->sp, rsi = new->sp, rdx = new CR3 root, rcx = per_cpu,
 *   r8 = &old->saved (set true once the context is complete; SMP).
 * RSP0 is re-armed at every switch from per_cpu->kstack_top (offset 8):
 * interrupts/syscalls from user land land on the CURRENT task's kernel
 * stack. CR3 with global kernel leaves only flushes the per-task user
 * translations (CR4.PGE is on since boot).
 * Frame layout (also task_sp_init): [0]=ra, [8..48]=callee-saved, 56
 * bytes. */
    .text
    .balign 16
    .globl task_switch
task_switch:
    push  %rbp
    push  %rbx
    push  %r12
    push  %r13
    push  %r14
    push  %r15
    mov   %rsp, (%rdi)     /* save the outgoing context */
    test  %r8, %r8         /* boot-context callers pass no saved flag */
    jz    1f
    movb  $1, (%r8)
1:
    mov   %rdx, %cr3       /* aspace switch (before loading new sp) */
    mov   8(%rcx), %rax    /* per_cpu->kstack_top */
    mov   %rax, tss+4(%rip) /* TSS.RSP0 = incoming task's kstack top */
    mov   %rsi, %rsp
    pop   %r15
    pop   %r14
    pop   %r13
    pop   %r12
    pop   %rbx
    pop   %rbp
    ret

/* task_sp_init(stack_top, entry) -> fresh-task sp. Frame must match
 * task_switch: [0]=ra, [8..48]=callee-saved. */
    .balign 16
    .globl task_sp_init
task_sp_init:
    lea   -56(%rdi), %rax
    and   $-16, %rax
    /* frame low -> high: r15 r14 r13 r12 rbx rbp ra (push order in
     * task_switch: the call pushes ra, then rbp..r15) */
    movq  $0, 0(%rax)
    movq  $0, 8(%rax)
    movq  $0, 16(%rax)
    movq  $0, 24(%rax)
    movq  $0, 32(%rax)
    movq  $0, 40(%rax)
    mov   %rsi, 48(%rax)    /* ra = entry */
    ret
