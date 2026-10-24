/* userspace ELFs: static, base 0x50000000 (moosk loader user window).
 * The stack is provided by the kernel at 0x60000000 (down). */
ENTRY(_start)
SECTIONS
{
    . = 0x50000000;

    .text : ALIGN(8) {
        *(.text.init)
        *(.text .text.*)
    }

    .rodata : ALIGN(8) {
        *(.rodata .rodata.*)
        *(.srodata .srodata.*)
    }

    .data : ALIGN(8) {
        *(.sdata .sdata.*)
        *(.data .data.*)
    }

    .bss (NOLOAD) : ALIGN(8) {
        *(.sbss .sbss.*)
        *(.bss .bss.*)
    }

    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .comment) }
}
