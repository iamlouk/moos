/* guest-crt0.S — host-arch guest entry (moos-host runner guests). Host
 * guests run in-process on the host stack with the natural calling
 * convention: _start(argc in x0/w0, argv in x1) -> main -> exit via the
 * runner trampoline. (The QEMU user ABI passes argc/argv on the user
 * stack instead — see user/crt0.S.) */
#if defined(__aarch64__)
    .text
    .globl _start
_start:
    bl      main
    mov     w1, w0          /* exit code */
    mov     x0, #2          /* MOOSK_SYS_EXIT */
    mov     x2, #0
    mov     x3, #0
    mov     x4, #0
    bl      moos_host_guest_syscall
1:  wfi
    b       1b
#elif defined(__x86_64__)
    .text
    .globl _start
_start:
    call    main
    mov     %eax, %esi      /* exit code */
    mov     $2, %edi        /* MOOSK_SYS_EXIT */
    xor     %edx, %edx
    xor     %ecx, %ecx
    xor     %r8d, %r8d
    call    moos_host_guest_syscall
1:  hlt
    jmp     1b
#else
#error "moos-host guest: unsupported host arch"
#endif
