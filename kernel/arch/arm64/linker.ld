/* moosk linker script — QEMU aarch64 virt, RAM at 0x40000000 */
OUTPUT_ARCH(aarch64)
ENTRY(_entry)

SECTIONS
{
    . = 0x40200000;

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
