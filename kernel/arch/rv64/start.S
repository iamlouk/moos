/* Startup: S-mode entry at 0x80200000 (OpenSBI fw_dynamic), hart 0.
 * a0 = hartid, a1 = dtb — passed through to kmain. */
    .section .text.init
    .globl _entry
_entry:
    /* gp must be loaded with relaxation off */
    .option push
    .option norelax
    la      gp, __global_pointer$
    .option pop
    la      sp, __stack_top

    /* zero .bss */
    la      t0, __bss_start
    la      t1, __bss_end
1:
    bgeu    t0, t1, 2f
    sd      zero, 0(t0)
    addi    t0, t0, 8
    j       1b
2:
    call    kmain

    /* kmain never returns; idle forever */
3:
    wfi
    j       3b
