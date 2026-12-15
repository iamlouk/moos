/* Trap entry — x86_64. Every vector shares one fat path.
 *
 * CPU frame (low -> high): [errcode if any] rip, cs, rflags,
 * [rsp, ss only when the origin is user]. Per-vector stubs normalize:
 * err-code vectors pop the pushed code and re-push it as the struct's
 * errcode copy; no-err vectors push a 0. Then stub pushes the vector.
 * trap_all saves COPIES of rip/cs/rflags/rsp/ss below it (iretq reads
 * the originals — same-privilege iretq pops 3, user-origin pops 5).
 *
 * gprs[0] (rax) is scratched in the kernel-origin branch (it computes
 * the interrupted rsp); the true rax is stashed right below the copies
 * (rax_saved) and reloaded in the epilogue. */
    .section .text.trap, "ax"

/* one stub per vector; \@ is the macro invocation counter = the vector.
 * The stub-table entries are emitted into .rodata.idtstubs in the same
 * invocation order, so idt_stubs[i] = stub_i. */
    .section .rodata.idtstubs, "a"
    .balign 8
    .globl idt_stubs
idt_stubs:
    .section .text.trap, "ax"

    .macro VSTUB err
    .balign 8
stub_\@:
    .if \err
    pop   %rax          /* move the hw errcode into the struct slot */
    push  %rax
    push  $\@
    jmp   trap_all
    .else
    push  $0
    push  $\@
    jmp   trap_all
    .endif
    .pushsection .rodata.idtstubs
    .quad stub_\@
    .popsection
    .endm

    /* vectors that carry an error code: 8, 10-14, 17 */
    .rept 8
    VSTUB 0
    .endr
    VSTUB 1
    VSTUB 0
    .rept 5
    VSTUB 1
    .endr
    VSTUB 0
    VSTUB 0
    VSTUB 1
    .rept 238
    VSTUB 0
    .endr

    .balign 16
    .globl trap_all
    .globl trap_all_end
trap_all:
    /* [rsp]=vector [+8]=errcode [+16]=rip [+24]=cs [+32]=rf
     * (user: [+40]=rsp [+48]=ss) */
    testb $3, 24(%rsp)      /* cs&3: 3 = trapped from user */
    jnz   1f
    /* kernel origin: no rsp/ss on the frame — placeholder slots,
     * the rsp one is patched after the gprs are saved */
    push  $0                /* ss copy */
    push  $0                /* rsp copy slot */
    jmp   2f
1:  /* user origin: rsp/ss are on the frame; the copy offsets stay a
     * constant 48 as the pushes track the original slots */
    pushq 48(%rsp)          /* ss copy */
    pushq 48(%rsp)          /* rsp copy */
2:  pushq 48(%rsp)          /* rflags copy */
    pushq 48(%rsp)          /* cs copy */
    pushq 48(%rsp)          /* rip copy */
    push  %r15
    push  %r14
    push  %r13
    push  %r12
    push  %r11
    push  %r10
    push  %r9
    push  %r8
    push  %rbp
    push  %rsi
    push  %rdi
    push  %rdx
    push  %rcx
    push  %rbx
    push  %rax
    /* rsp = frame base. Patch the kernel-origin rsp slot now that
     * every register is safely in the frame (rax is free scratch):
     * interrupted rsp = frame+200 (the hw rsp_orig position) */
    testb $3, 184(%rsp)     /* cs_orig */
    jnz   3f
    lea   200(%rsp), %rax
    mov   %rax, 144(%rsp)
3:
    /* TRIPWIRE (permanent, SMP): %gs:0 must be &cpus[i] — a corrupt
     * per-cpu base (gs slot not set / clobbered) makes every per-cpu
     * access in the handler read and write ANOTHER cpu's struct (the
     * silent SMP wedges). rax/r11 are free (the true rax is in the
     * frame). Panic BEFORE any further frame use. */
    mov   %gs:0, %rax
    lea   cpus(%rip), %r11
    cmp   %r11, %rax
    jb    8f
    lea   128(%r11), %r11   /* SMP_MAX_CPUS * sizeof(struct per_cpu) */
    cmp   %r11, %rax
    jae   8f
    jmp   9f
8:  lea   panic_stack_top(%rip), %rsp
    call  x86_trap_bad_percpu  /* noreturn, C link */
9:
    /* XMM/SSE state: the C struct is { xmm[512]; gprs[15]; ... } = 688B,
     * so the frame grows by exactly 512 below the gprs (rsp+512 = gprs).
     * fxsave needs a 16-aligned address; align via rax (the slack lands
     * below the frame, unused). AVX (YMM) not saved. */
    sub   $512, %rsp
    mov   %rsp, %rax
    and   $-16, %rax
    fxsave (%rax)
    mov   %rsp, %rdi
    call  trap_dispatch
    /* TRIPWIRE (exit, permanent, SMP): %gs:0 must still be &cpus[i] —
     * the C handler (or anything it called) corrupting the per-cpu base
     * is the root poisoning. r11 is free (its live value is in the
     * frame, restored by the pops below). */
    mov   %gs:0, %rax
    lea   cpus(%rip), %r11
    cmp   %r11, %rax
    jb    8f
    lea   128(%r11), %r11
    cmp   %r11, %rax
    jae   8f
    jmp   9f
8:  lea   panic_stack_top(%rip), %rsp
    call  x86_trap_bad_percpu_exit /* noreturn, C link */
9:
    /* epilogue: mirror of the pushes; rax (syscall return value)
     * comes back from the gprs slot, untouched */
    mov   %rsp, %rax
    and   $-16, %rax
    fxrstor (%rax)
    add   $512, %rsp
    pop   %rax
    pop   %rbx
    pop   %rcx
    pop   %rdx
    pop   %rdi
    pop   %rsi
    pop   %rbp
    pop   %r8
    pop   %r9
    pop   %r10
    pop   %r11
    pop   %r12
    pop   %r13
    pop   %r14
    pop   %r15
    add   $24, %rsp         /* rip, cs, rflags copies */
    add   $16, %rsp         /* rsp, ss copies */
    add   $16, %rsp         /* vector, errcode */
    iretq
trap_all_end:

/* First entry to U-mode: rdi = trapframe built by the loader (placed at
 * task kernel stack top - TRAPFRAME_SIZE (688, x86_64 trapframe.hh)).
 * Build the iretq frame at the stack top and return into user. */
    .balign 16
    .globl user_ret
user_ret:
    mov   %rdi, %rax
    fxrstor (%rax)          /* XMM state at frame offset 0 */
    lea   688(%rax), %rsp   /* task kernel stack top */
    pushq 664(%rax)         /* ss */
    pushq 656(%rax)         /* rsp */
    pushq 648(%rax)         /* rflags */
    pushq 640(%rax)         /* cs */
    pushq 632(%rax)         /* rip */
    mov   624(%rax), %r15
    mov   616(%rax), %r14
    mov   608(%rax), %r13
    mov   600(%rax), %r12
    mov   592(%rax), %r11
    mov   584(%rax), %r10
    mov   576(%rax), %r9
    mov   568(%rax), %r8
    mov   544(%rax), %rdi   /* argc */
    mov   552(%rax), %rsi   /* argv */
    mov   560(%rax), %rbp
    mov   520(%rax), %rbx
    mov   536(%rax), %rdx
    mov   528(%rax), %rcx
    mov   512(%rax), %rax   /* rax LAST */
    iretq

/* dedicated stack for trap_loop_panic: the trapping sp may be unusable */
    .section .bss, "aw", @nobits
    .balign 16
panic_stack:
    .skip 4096
    .globl panic_stack_top
panic_stack_top:
