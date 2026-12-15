/* Startup — QEMU pc (multiboot, flat image at 1 MiB).
 *
 * QEMU's multiboot loader (hw/i386/multiboot.c) scans the flat image for
 * the a.out-kludge header, loads it at load_addr, zeroes to bss_end_addr
 * and jumps to entry_addr in 32-bit protected mode with paging off.
 * The stub raises PAE + long mode on the static identity tables and
 * enters kmain(cpu=0, dtb=<fw_cfg loaded buffer>) in 64-bit mode.
 *
 * The dtb cannot ride on the command line (x86 machines have no -dtb):
 * x86_boot_dtb() reads opt/moos,dtb out of fw_cfg (see fwcfg.c). */
#define MB_MAGIC   0x1BADB002
#define MB_FLAGS   0x00010000 /* HAS_ADDR (a.out kludge); no info needed */
#define MB_CHECK   (-(MB_MAGIC + MB_FLAGS))

    .section .text.boot, "ax"
    .balign 4
    .globl _mb_entry
_mb_entry:
    .long MB_MAGIC
    .long MB_FLAGS
    .long MB_CHECK
    .long 0x100000     /* header_addr */
    .long 0x100000     /* load_addr */
    .long __load_end   /* load_end_addr (file data ends here) */
    .long __bss_end    /* bss_end_addr */
    .long stub_start   /* entry_addr: the code BELOW the header */

    .code32
stub_start:
    cli
    cld
    lgdt  (gdt32_desc)
    ljmp  $0x08, $1f
1:
    mov   $0x18, %ax
    mov   %ax, %ds
    mov   %ax, %es
    mov   %ax, %ss
    mov   %ax, %fs
    mov   %ax, %gs
    mov   $__stack_top, %esp
    and   $-16, %esp          /* SysV: 16-aligned before call (SSE users) */

    /* .bss: qemu zeroes to bss_end_addr, but do not rely on it */
    mov   $__bss_start, %edi
    mov   $__bss_end, %ecx
    sub   %edi, %ecx
    shrl  $2, %ecx
    xor   %eax, %eax
    rep   stosl

    /* PAE + PGE, boot tables, EFER.LME, paging on.
     * CR4 also gets OSFXSR (0x200) | OSXMMEXCPT (0x400): without them every
     * SSE/FP insn (incl. the fxsave/fxrstor in task_switch/trap_entry)
     * #UDs. CR0.TS is cleared below so FP is not trapped. */
    mov   %cr4, %eax
    orl   $0x2A0, %eax         /* PAE | PGE | OSFXSR (fxsave/fxrstor need it) */
    mov   %eax, %cr4
    mov   %cr0, %eax
    andl  $~8, %eax           /* clear TS (task switched): FP usable now */
    mov   %eax, %cr0
    mov   $boot_pml4, %eax
    mov   %eax, %cr3
    mov   $0xC0000080, %ecx    /* EFER */
    rdmsr
    orl   $0x900, %eax         /* LME | NXE (bit-63 NX in PTEs) */
    wrmsr
    mov   %cr0, %eax
    orl   $0x80000001, %eax    /* PG | PE */
    mov   %eax, %cr0
    ljmp  $0x10, $2f

    /* bootstrap GDT: 0x08 = 32-bit code, 0x10 = 64-bit code, 0x18 = data
     * (init loads the full kernel GDT + TSS) */
    .balign 8
gdt32:
    .quad 0
    .quad 0x00CF9A000000FFFF
    .quad 0x00209A0000000000
    .quad 0x00CF92000000FFFF
gdt32_end:
gdt32_desc:
    .word gdt32_end - gdt32 - 1
    .long gdt32

    .code64
2:
    /* 64-bit (kernel) code seg 0x10 is active; reload the data segs */
    xor   %ax, %ax
    mov   %ax, %ds
    mov   %ax, %es
    mov   %ax, %ss
    mov   %ax, %fs
    mov   %ax, %gs

    /* per-cpu base for the boot cpu (SMP): x86_gs_slot[0] =
     * { &cpus[0], &x86_tss[0] } and IA32_GS_BASE = &x86_gs_slot[0], so
     * this_cpu() (percpu.S) reads %gs:0 and switch.S finds the TSS at
     * %gs:8. APs do the same for their own slot in ap_entry64. */
    lea   cpus(%rip), %rax
    lea   x86_tss(%rip), %rcx
    lea   x86_gs_slot(%rip), %rdx
    mov   %rax, (%rdx)
    mov   %rcx, 8(%rdx)
    mov   $0xC0000101, %ecx    /* IA32_GS_BASE */
    mov   %rdx, %rax
    xor   %edx, %edx
    wrmsr

    call  x86_boot_dtb         /* fw_cfg dtb -> rax */
    mov   %rax, %rsi
    xor   %edi, %edi           /* cpu 0 */
    call  kmain
3:
    cli
    hlt
    jmp   3b

/* boot tables: identity map 0..512 GiB with 1 GiB leaves (global, so
 * kernel translations survive per-task CR3 switches). Same tables are
 * the kernel root; mmu_init just announces them.
 *
 * The first 1 GiB is walked through boot_pd/boot_pt instead of a single
 * 1 GiB leaf so that the 4 KiB page at VA 0 can be left unmapped: a NULL
 * deref must fault, not read whatever the firmware left at physical 0.
 * The carve-out has to be 4 KiB granular because the kernel itself is
 * loaded at 1 MiB, inside that first 1 GiB — a 2 MiB page would unmap
 * the kernel. */
    .data
    .balign 4096
    .globl boot_pdpt
boot_pdpt:
    .quad  boot_pd + 0x3       /* P|RW: first 1 GiB via boot_pd */
    .set   i, 1
    .rept  511
    .quad  (i << 30) | 0x183   /* P|RW|PS|G */
    .set   i, i+1
    .endr
    .balign 4096
boot_pd:
    .quad  boot_pt + 0x3       /* P|RW: first 2 MiB via boot_pt */
    .set   i, 1
    .rept  511
    .quad  (i << 21) | 0x183   /* P|RW|PS|G */
    .set   i, i+1
    .endr
    .balign 4096
boot_pt:
    .quad  0                   /* VA 0: never mapped */
    .set   i, 1
    .rept  511
    .quad  (i << 12) | 0x103   /* P|RW|G */
    .set   i, i+1
    .endr
    .balign 4096
    .globl boot_pml4
boot_pml4:
    .quad boot_pdpt + 0x3      /* P|RW */
    .rept 511
    .quad 0
    .endr
