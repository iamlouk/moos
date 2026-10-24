/* apps: freestanding userspace ELFs, entry _start, base 0x1000
 * (the moosk loader will decide real load policy) */
ENTRY(_start)
SECTIONS
{
    . = 0x1000;

    .text : ALIGN(8) {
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
