/* S-mode trap entry: big fat save/restore, no nesting.
 * sepc/sstatus go into the frame too: sched_tick may switch tasks inside
 * the handler, and the deferred sret must not see another trap's stale
 * CSRs (sepc would redirect, cleared SPP would drop us to U-mode).
 *
 * PER-CPU (SMP): tp always holds &cpus[cpu] while executing kernel code
 * (set once per hart, -ffixed-x4). sscratch is a MODE SENTINEL:
 *   U-mode: sscratch = &cpus[cpu]  (the per-cpu pointer, needed because
 *           user code may trash tp; the entry swap also stashes the
 *           user sp in it)
 *   S-mode: sscratch = 0           (nothing to stash: the kernel stack
 *           is already the current sp)
 * The entry distinguishes the origin by the swapped-in value being zero,
 * NOT by reading sstatus into a scratch register: at trap entry EVERY
 * general register is live (x1 is ra!), so there is no free scratch
 * register before the frame exists. The old code tested SPP in x1 and
 * stored the masked sstatus into x1's frame slot — the exit then
 * restored ra = 0x100 (S-origin) or 0 (U-origin), so any LEAF function
 * interrupted by a tick returned to 0x100 (the rare jump-to-0x100
 * crash) and any user leaf function returning from a syscall jumped to
 * 0 (the deterministic "cause 12, epc 0x0" user faults).
 *
 * U-mode traps run on the CURRENT task's kernel stack: the kernel stack
 * top comes from per_cpu.kstack_top (offset 8). The frame would
 * otherwise land on the user stack, which is unmapped in other aspaces —
 * a blocked or exiting user task would fault when its context is saved.
 * x4 in the saved frame is prologue garbage: the user value is dead by
 * policy. */
    .section .text.trap, "ax"
    .balign 4
    .globl trap_entry
trap_entry:
    csrrw   sp, sscratch, sp /* U: sp = &per_cpu, sscratch = user sp
                              * S: sp = 0 (sentinel), sscratch = ksp */
    beqz    sp, 2f           /* zero => trapped from S-mode */
    /* U-mode origin: sp = &per_cpu (swapped in), sscratch = user sp.
     * tp must be set from sp BEFORE sp is reloaded — the per-cpu pointer
     * only exists in the swap-in value. The user's x4 is dead here by
     * policy (user programs are built TLS-free; x4 is not preserved). */
    mv      tp, sp       /* tp = per-cpu ptr (kernel-owned) */
    ld      sp, 8(sp)    /* sp = this task's kernel stack top */
    addi    sp, sp, -528 /* frame at the top of the kernel stack */
    sd      x1, 0(sp)    /* x1 (ra) is LIVE: save it before using x1 */
    csrr    x1, sscratch /* the user sp stashed by the swap */
    sd      x1, 8(sp)
    csrw    sscratch, zero /* S-mode sentinel: a nested trap (irqs are
                            * off here, so none can arrive before this
                            * point) must take the S-path */
    j       3f
2:  /* S-mode origin: sp = 0 sentinel, sscratch = the trapping sp. tp
     * ALREADY holds &cpus[cpu] (kernel code keeps it; -ffixed-x4). Do
     * NOT read it from sscratch: during a U-origin handler sscratch
     * holds the USER sp (stashed by the entry swap), and an interrupt
     * nested in that window used to load tp with the user pointer —
     * every per-cpu access in the nested handler then ran through user
     * memory, and the exit's csrw sscratch, tp made the poison sticky. */
    csrrw   sp, sscratch, sp /* sp = trapping sp, sscratch = 0 */
    addi    sp, sp, -528
    sd      x1, 0(sp)    /* x1 (ra) is LIVE: save it before using x1 */
    addi    x1, sp, 528  /* the addi clobbered x2 (== sp): record the */
    sd      x1, 8(sp)    /* TRAPPING sp */
3:  sd      x3, 16(sp)
    /* TRAPWIRE (permanent): tp must be &cpus[i]. A U-trap entered with a
     * poisoned sscratch (a user pointer) reaches here with tp/sp
     * pointing into the user address space and would build the trap
     * frame on a user page — kernel state on a user page = the silent
     * SMP wedges. x1 is saved (both paths), free as scratch; x4 is dead
     * by policy. Panic BEFORE any frame store lands on a user page. */
    la      x1, cpus
    bltu    tp, x1, 9f /* below cpus[]: poisoned */
    addi    x1, x1, 128 /* SMP_MAX_CPUS * sizeof(struct per_cpu) = 128 */
    bgeu    tp, x1, 9f /* at/above the end: poisoned */
    j       4f
9:  la      sp, panic_stack_top
    call    trap_bad_percpu /* noreturn */
4:
    /* trap-loop guard: a SYNCHRONOUS fault whose epc lies inside the
     * trap-entry code itself means the handler is faulting (e.g. the
     * frame prologue storing to a user page without SUM). Panic instead
     * of looping forever. Interrupts skip the check: they may legally
     * arrive while handler code runs (mm_lock re-enables irqs so
     * allocations can sleep). x1/x3 are saved above, free as scratch. */
    csrr    x1, scause
    bltz    x1, 1f /* bit 63 set = interrupt: epc-in-handler is legal */
    csrr    x1, sepc
    la      x3, trap_entry
    bltu    x1, x3, 1f
    la      x3, trap_handlers_end
    bgeu    x1, x3, 1f
    la      sp, panic_stack_top /* trapping sp may be unusable */
    call    trap_loop_panic
1:
    sd      x4, 24(sp)
    sd      x5, 32(sp)
    sd      x6, 40(sp)
    sd      x7, 48(sp)
    sd      x8, 56(sp)
    sd      x9, 64(sp)
    sd      x10, 72(sp)
    sd      x11, 80(sp)
    sd      x12, 88(sp)
    sd      x13, 96(sp)
    sd      x14, 104(sp)
    sd      x15, 112(sp)
    sd      x16, 120(sp)
    sd      x17, 128(sp)
    sd      x18, 136(sp)
    sd      x19, 144(sp)
    sd      x20, 152(sp)
    sd      x21, 160(sp)
    sd      x22, 168(sp)
    sd      x23, 176(sp)
    sd      x24, 184(sp)
    sd      x25, 192(sp)
    sd      x26, 200(sp)
    sd      x27, 208(sp)
    sd      x28, 216(sp)
    sd      x29, 224(sp)
    sd      x30, 232(sp)
    sd      x31, 240(sp)
    csrr    t0, sepc
    sd      t0, 248(sp)
    csrr    t0, sstatus
    sd      t0, 256(sp)
    /* FP state: saved unconditionally (mstatus.FS is on kernel-wide) so
     * the C handler may use FP freely; restored on the exit path below.
     * t0 (x5) is saved above, free as scratch. */
    fsd     f0, 264(sp)
    fsd     f1, 272(sp)
    fsd     f2, 280(sp)
    fsd     f3, 288(sp)
    fsd     f4, 296(sp)
    fsd     f5, 304(sp)
    fsd     f6, 312(sp)
    fsd     f7, 320(sp)
    fsd     f8, 328(sp)
    fsd     f9, 336(sp)
    fsd     f10, 344(sp)
    fsd     f11, 352(sp)
    fsd     f12, 360(sp)
    fsd     f13, 368(sp)
    fsd     f14, 376(sp)
    fsd     f15, 384(sp)
    fsd     f16, 392(sp)
    fsd     f17, 400(sp)
    fsd     f18, 408(sp)
    fsd     f19, 416(sp)
    fsd     f20, 424(sp)
    fsd     f21, 432(sp)
    fsd     f22, 440(sp)
    fsd     f23, 448(sp)
    fsd     f24, 456(sp)
    fsd     f25, 464(sp)
    fsd     f26, 472(sp)
    fsd     f27, 480(sp)
    fsd     f28, 488(sp)
    fsd     f29, 496(sp)
    fsd     f30, 504(sp)
    fsd     f31, 512(sp)
    csrr    t0, fcsr
    sd      t0, 520(sp)
    mv      a0, sp
    call    trap_dispatch
    /* TRAPWIRE (exit): tp must still be &cpus[i] here — the C handler
     * (or anything it called) corrupting tp is the root poisoning. */
    la      x1, cpus
    bltu    tp, x1, 8f /* below cpus[]: corrupt */
    addi    x1, x1, 128
    bgeu    tp, x1, 8f /* at/above the end: corrupt */
    j       7f
8:  la      sp, panic_stack_top
    call    trap_bad_percpu_exit /* noreturn */
7:  /* Re-arm sscratch for the RETURN mode, decided by the saved sstatus
     * (SPP): &per_cpu for a return to U-mode, the 0 sentinel for a
     * return to S-mode. x30 is scratch here (restored below).
     *
     * U-mode return: sstatus is restored with SIE=0 and SPIE=1, and
     * sscratch is armed AFTER that. Otherwise an interrupt landing
     * between the sstatus restore (SIE=1) and sret would enter with
     * sscratch = &per_cpu, take the U-path and build its frame on top
     * of THIS one. sret sets SIE from SPIE, so U-mode still runs with
     * S-interrupts enabled. */
    ld      x30, 256(sp)
    andi    x30, x30, 0x100 /* SSTATUS_SPP */
    bnez    x30, 5f         /* S-mode return */
    ld      t6, 248(sp)
    csrw    sepc, t6
    ld      t6, 256(sp)
    li      x30, -3 /* ~0x2: clear SIE */
    and     t6, t6, x30
    ori     t6, t6, 0x20 /* set SPIE */
    csrw    sstatus, t6
    csrw    sscratch, tp /* arm LAST: SIE=0, no trap can intervene */
    j       6f
5:  /* S-mode return: sscratch stays 0 (set at entry / by task_switch) */
    ld      t6, 248(sp)
    csrw    sepc, t6
    ld      t6, 256(sp)
    csrw    sstatus, t6
    csrw    sscratch, zero
6:  fld     f0, 264(sp)
    fld     f1, 272(sp)
    fld     f2, 280(sp)
    fld     f3, 288(sp)
    fld     f4, 296(sp)
    fld     f5, 304(sp)
    fld     f6, 312(sp)
    fld     f7, 320(sp)
    fld     f8, 328(sp)
    fld     f9, 336(sp)
    fld     f10, 344(sp)
    fld     f11, 352(sp)
    fld     f12, 360(sp)
    fld     f13, 368(sp)
    fld     f14, 376(sp)
    fld     f15, 384(sp)
    fld     f16, 392(sp)
    fld     f17, 400(sp)
    fld     f18, 408(sp)
    fld     f19, 416(sp)
    fld     f20, 424(sp)
    fld     f21, 432(sp)
    fld     f22, 440(sp)
    fld     f23, 448(sp)
    fld     f24, 456(sp)
    fld     f25, 464(sp)
    fld     f26, 472(sp)
    fld     f27, 480(sp)
    fld     f28, 488(sp)
    fld     f29, 496(sp)
    fld     f30, 504(sp)
    fld     f31, 512(sp)
    ld      x31, 520(sp)
    csrw    fcsr, x31
    ld      x1, 0(sp)
    ld      x3, 16(sp)
    /* x4 (tp) is NOT restored: it holds &cpus[cpu] and the frame's copy
     * is the per-cpu pointer of the cpu the trap was ENTERED on. A task
     * preempted on one cpu and resumed on another would restore the
     * wrong cpu's pointer here, and every per-cpu access afterwards
     * (this_cpu()->current/idle/kstack_top) would hit the wrong cpu —
     * the "stale current" corruption. task_switch re-establishes tp for
     * the cpu it resumes on; user x4 is dead by policy (-ffixed-x4). */
    ld      x5, 32(sp)
    ld      x6, 40(sp)
    ld      x7, 48(sp)
    ld      x8, 56(sp)
    ld      x9, 64(sp)
    ld      x10, 72(sp)
    ld      x11, 80(sp)
    ld      x12, 88(sp)
    ld      x13, 96(sp)
    ld      x14, 104(sp)
    ld      x15, 112(sp)
    ld      x16, 120(sp)
    ld      x17, 128(sp)
    ld      x18, 136(sp)
    ld      x19, 144(sp)
    ld      x20, 152(sp)
    ld      x21, 160(sp)
    ld      x22, 168(sp)
    ld      x23, 176(sp)
    ld      x24, 184(sp)
    ld      x25, 192(sp)
    ld      x26, 200(sp)
    ld      x27, 208(sp)
    ld      x28, 216(sp)
    ld      x29, 224(sp)
    ld      x30, 232(sp)
    ld      x31, 240(sp)
    ld      x2, 8(sp) /* trapping sp; LAST: sp leaves the frame */
    sret

/* First entry to U-mode: a0 = trapframe built by the loader.
 * Same restore sequence as trap_entry, then sret into user. */
    .globl user_ret
user_ret:
    mv      sp, a0
    mv      x30, tp /* stash &cpus[cpu]: x30 is caller-saved (dead on
                     * entry) and restored last, so it survives the
                     * register restore below until sscratch is armed. */
    ld      x1, 0(sp)
    ld      x3, 16(sp)
    /* x4 (tp) is NOT restored: see the trap_entry exit note. */
    ld      x5, 32(sp)
    ld      x6, 40(sp)
    ld      x7, 48(sp)
    ld      x8, 56(sp)
    ld      x9, 64(sp)
    ld      x10, 72(sp)
    ld      x11, 80(sp)
    ld      x12, 88(sp)
    ld      x13, 96(sp)
    ld      x14, 104(sp)
    ld      x15, 112(sp)
    ld      x16, 120(sp)
    ld      x17, 128(sp)
    ld      x18, 136(sp)
    ld      x19, 144(sp)
    ld      x20, 152(sp)
    ld      x21, 160(sp)
    ld      x22, 168(sp)
    ld      x23, 176(sp)
    ld      x24, 184(sp)
    ld      x25, 192(sp)
    ld      x26, 200(sp)
    ld      x27, 208(sp)
    ld      x28, 216(sp)
    ld      x29, 224(sp)
    ld      t6, 248(sp)
    csrw    sepc, t6
    ld      t6, 256(sp)
    andi    t6, t6, -3 /* ~0x2: clear SIE */
    ori     t6, t6, 0x20 /* set SPIE: sret re-enables S-interrupts */
    csrw    sstatus, t6
    csrw    sscratch, x30 /* arm LAST, while SIE=0: the frame restores
                           * the USER tp into x4 above and no trap can
                           * intervene between here and sret */
    fld     f0, 264(sp)
    fld     f1, 272(sp)
    fld     f2, 280(sp)
    fld     f3, 288(sp)
    fld     f4, 296(sp)
    fld     f5, 304(sp)
    fld     f6, 312(sp)
    fld     f7, 320(sp)
    fld     f8, 328(sp)
    fld     f9, 336(sp)
    fld     f10, 344(sp)
    fld     f11, 352(sp)
    fld     f12, 360(sp)
    fld     f13, 368(sp)
    fld     f14, 376(sp)
    fld     f15, 384(sp)
    fld     f16, 392(sp)
    fld     f17, 400(sp)
    fld     f18, 408(sp)
    fld     f19, 416(sp)
    fld     f20, 424(sp)
    fld     f21, 432(sp)
    fld     f22, 440(sp)
    fld     f23, 448(sp)
    fld     f24, 456(sp)
    fld     f25, 464(sp)
    fld     f26, 472(sp)
    fld     f27, 480(sp)
    fld     f28, 488(sp)
    fld     f29, 496(sp)
    fld     f30, 504(sp)
    fld     f31, 512(sp)
    ld      t6, 520(sp)
    csrw    fcsr, t6
    ld      x30, 232(sp)
    ld      x31, 240(sp)
    ld      x2, 8(sp) /* user sp; LAST: sp leaves the frame */
    sret

    .globl trap_handlers_end
trap_handlers_end:

/* dedicated stack for trap_loop_panic: the trapping sp may point at a
 * user page the S-mode handler cannot store to (the very bug the guard
 * catches), so the panic path must not reuse it */
    .section .bss,"aw",@nobits
    .balign 16
panic_stack:
    .skip 4096
    .globl panic_stack_top /* also used by switch.S's tripwire */
panic_stack_top:
