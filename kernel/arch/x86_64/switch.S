/* Task context switch (x86_64): callee-saved regs + ra, then CR3, then
 * the TSS RSP0, then the incoming context.
 * task_switch(&old_sp, new_sp, new_root, per_cpu, &old->saved):
 *   rdi = &old->sp, rsi = new->sp, rdx = new CR3 root, rcx = per_cpu,
 *   r8 = &old->saved (set true once the context is complete; SMP).
 * RSP0 is re-armed at every switch from per_cpu->kstack_top (offset 8):
 * interrupts/syscalls from user land land on the CURRENT task's kernel
 * stack. CR3 with global kernel leaves only flushes the per-task user
 * translations (CR4.PGE is on since boot).
 * Frame layout (also task_sp_init): [0..512)=XMM state (fxsave area,
 * * 16-byte aligned), [512..560)=callee-saved, [560]=ra, 568 bytes total.
 * AVX (YMM) state is NOT saved yet — no AVX users in kernel/user today. */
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
    /* rsp is now 8 mod 16; sub 520 -> 16-aligned fxsave area below the
     * gprs: [rsp..rsp+512) = XMM, [rsp+512..560) = gprs, [rsp+560] = ra */
    sub   $520, %rsp
    /* fxsave needs a 16-aligned address; the boot path has a latent 8B
     * stack misalignment, so align explicitly instead of assuming rsp */
    mov   %rsp, %rax
    and   $-16, %rax
    fxsave (%rax)
    mov   %rsp, (%rdi)     /* save the outgoing context */
    test  %r8, %r8         /* boot-context callers pass no saved flag */
    jz    1f
    movb  $1, (%r8)
1:
    /* TRIPWIRE (permanent, SMP): rcx must be &cpus[i] — a wrong per-cpu
     * pointer means the caller's per-cpu state is corrupt (the silent
     * SMP wedges). rax/r11 are dead here (rax reloads below). */
    lea   cpus(%rip), %rax
    cmp   %rax, %rcx
    jb    2f
    add   $128, %rax       /* SMP_MAX_CPUS * sizeof(struct per_cpu) */
    cmp   %rax, %rcx
    jae   2f
    jmp   3f
2:  lea   panic_stack_top(%rip), %rsp
    call  x86_trap_bad_percpu_switch /* noreturn, C link */
3:
    mov   %rdx, %cr3       /* aspace switch (before loading new sp) */
    mov   %gs:8, %r11      /* this cpu's TSS (per-cpu slot at gs:8) */
    mov   8(%rcx), %rax    /* per_cpu->kstack_top */
    mov   %rax, 4(%r11)    /* TSS.RSP0 = incoming task's kstack top */
    mov   %rsi, %rsp
    mov   %rsp, %rax
    and   $-16, %rax
    fxrstor (%rax)
    add   $520, %rsp
    pop   %r15
    pop   %r14
    pop   %r13
    pop   %r12
    pop   %rbx
    pop   %rbp
    ret

/* task_sp_init(stack_top, entry) -> fresh-task sp. Frame must match
 * task_switch: [0..512)=XMM (zeroed), [512..560)=callee-saved,
 * [560]=ra. */
    .balign 16
    .globl task_sp_init
task_sp_init:
    lea   -568(%rdi), %rax
    and   $-16, %rax
    sub   $8, %rax            /* SysV: entry rsp must be 8 mod 16 after ret;
                               * fxsave alignment is done explicitly in
                               * task_switch, so the frame itself need not be
                               * 16-aligned */
    /* frame low -> high: xmm[512], r15 r14 r13 r12 rbx rbp (at +512),
     * ra (at +560; push order in task_switch: call pushes ra, then
     * rbp..r15, then the fxsave area lands below) */
    movq  $0, 0(%rax)
    movq  $0, 8(%rax)
    movq  $0, 16(%rax)
    movq  $0, 24(%rax)
    movq  $0, 32(%rax)
    movq  $0, 40(%rax)
    movq  $0, 48(%rax)
    movq  $0, 56(%rax)
    movq  $0, 64(%rax)
    movq  $0, 72(%rax)
    movq  $0, 80(%rax)
    movq  $0, 88(%rax)
    movq  $0, 96(%rax)
    movq  $0, 104(%rax)
    movq  $0, 112(%rax)
    movq  $0, 120(%rax)
    movq  $0, 128(%rax)
    movq  $0, 136(%rax)
    movq  $0, 144(%rax)
    movq  $0, 152(%rax)
    movq  $0, 160(%rax)
    movq  $0, 168(%rax)
    movq  $0, 176(%rax)
    movq  $0, 184(%rax)
    movq  $0, 192(%rax)
    movq  $0, 200(%rax)
    movq  $0, 208(%rax)
    movq  $0, 216(%rax)
    movq  $0, 224(%rax)
    movq  $0, 232(%rax)
    movq  $0, 240(%rax)
    movq  $0, 248(%rax)
    movq  $0, 256(%rax)
    movq  $0, 264(%rax)
    movq  $0, 272(%rax)
    movq  $0, 280(%rax)
    movq  $0, 288(%rax)
    movq  $0, 296(%rax)
    movq  $0, 304(%rax)
    movq  $0, 312(%rax)
    movq  $0, 320(%rax)
    movq  $0, 328(%rax)
    movq  $0, 336(%rax)
    movq  $0, 344(%rax)
    movq  $0, 352(%rax)
    movq  $0, 360(%rax)
    movq  $0, 368(%rax)
    movq  $0, 376(%rax)
    movq  $0, 384(%rax)
    movq  $0, 392(%rax)
    movq  $0, 400(%rax)
    movq  $0, 408(%rax)
    movq  $0, 416(%rax)
    movq  $0, 424(%rax)
    movq  $0, 432(%rax)
    movq  $0, 440(%rax)
    movq  $0, 448(%rax)
    movq  $0, 456(%rax)
    movq  $0, 464(%rax)
    movq  $0, 472(%rax)
    movq  $0, 480(%rax)
    movq  $0, 488(%rax)
    movq  $0, 496(%rax)
    movq  $0, 504(%rax)
    movq  $0, 512(%rax)
    movq  $0, 520(%rax)
    movq  $0, 528(%rax)
    movq  $0, 536(%rax)
    movq  $0, 544(%rax)
    movq  $0, 552(%rax)
    movq  $0, 560(%rax)
    mov   %rsi, 568(%rax)   /* ra = entry (sp+568 = stack_top-8 slot) */
    ret
