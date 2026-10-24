/* userspace ELFs: static, base 0x50000000 (moosk loader user window).
 * The stack is provided by the kernel at 0x60000000 (down).
 * Segments are page-aligned so overlapping PT_LOADs can never share a
 * page (the loader maps whole pages with one prot per page). */
ENTRY(_start)
SECTIONS
{
    . = 0x50000000;

    .text : ALIGN(0x1000) {
        *(.text.init)
        *(.text .text.*)
    }

    . = ALIGN(0x1000);
    .rodata : ALIGN(0x1000) {
        *(.rodata .rodata.*)
        *(.srodata .srodata.*)
    }

    . = ALIGN(0x1000);
    .data : ALIGN(0x1000) {
        *(.sdata .sdata.*)
        *(.data .data.*)
    }

    .bss (NOLOAD) : ALIGN(0x1000) {
        *(.sbss .sbss.*)
        *(.bss .bss.*)
    }

    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .comment) }
}
