/* moosk linker script — QEMU riscv64 virt, OpenSBI loads us at 0x80200000 */
OUTPUT_ARCH(riscv)
ENTRY(_entry)

SECTIONS
{
    . = 0x80200000;

    .text : {
        KEEP(*(.text.init))
        *(.text .text.*)
    }

    .rodata : ALIGN(8) {
        *(.rodata .rodata.*)
        *(.srodata .srodata.*)
        . = ALIGN(8);
        __shell_cmds_start = .;
        KEEP(*(.shell_cmds))
        __shell_cmds_end = .;
    }

    .data : ALIGN(8) {
        __global_pointer$ = . + 0x800;
        *(.sdata .sdata.*)
        *(.data .data.*)
    }

    .bss : ALIGN(8) {
        __bss_start = .;
        *(.sbss .sbss.*)
        *(.bss .bss.*)
        . = ALIGN(8);
        __bss_end = .;
    }

    . = ALIGN(16);
    __stack_bottom = .;
    .stack (NOLOAD) : {
        . += 16K;
    }
    __stack_top = .;

    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .comment) }
}
