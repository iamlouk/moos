/* C runtime entry: sp points at argc, then argv[] as moosk::strref
 * (ptr + len, 16 bytes each) terminated by a {0,0} entry.
 * Calls main(argc, argv); its return value becomes moosk_exit(code). */
    .section .text.init
    .globl _start
#if defined(__riscv)
_start:
    lw      a0, 0(sp)
    addi    a1, sp, 8
    call    main
    li      a7, 2           /* MOOSK_SYS_EXIT */
    ecall
1:  wfi
    j       1b
#elif defined(__aarch64__)
_start:
    ldr     w0, [sp]
    add     x1, sp, #8
    bl      main
    mov     w8, #2          /* MOOSK_SYS_EXIT */
    brk     #0              /* syscall trap (see lib/moosk/moosk/syscall.hh) */
1:  wfi
    b       1b
#elif defined(__x86_64__)
_start:
    mov   (%rsp), %rdi        /* argc */
    lea   8(%rsp), %rsi       /* argv */
    call  main
    mov   %rax, %rdi         /* exit code */
    mov   $2, %rax           /* MOOSK_SYS_EXIT */
    int   $0x80
1:  hlt
    jmp   1b
#else
#error "moos: unsupported arch"
#endif
