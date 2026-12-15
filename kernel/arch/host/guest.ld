/* host-runner guest ELFs: static, base 0x100000000000 (the hosted user VA
 * window — the only range macOS arm64 allows MAP_FIXED in), segments
 * 16 KiB aligned (the host page size on macOS arm64). The stack comes from
 * the loader at USTACK_TOP (kernel/syscall.cc, MOOSK_HOSTED). */
ENTRY(_start)
SECTIONS
{
    . = 0x100000000000;

    .text : ALIGN(0x4000) {
        *(.text.init)
        *(.text .text.*)
    }

    . = ALIGN(0x4000);
    .rodata : ALIGN(0x4000) {
        *(.rodata .rodata.*)
        *(.srodata .srodata.*)
    }

    . = ALIGN(0x4000);
    .data : ALIGN(0x4000) {
        *(.sdata .sdata.*)
        *(.data .data.*)
    }

    .bss (NOLOAD) : ALIGN(0x4000) {
        *(.sbss .sbss.*)
        *(.bss .bss.*)
    }

    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .comment) }
}
