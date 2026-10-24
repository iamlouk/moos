/* moosk linker script — x86_64, loaded by QEMU's multiboot loader as a
 * FLAT image at 1 MiB (the ELF is x86-64 and multiboot only supports
 * ELF32; the a.out-kludge header in start.S carries the load/entry
 * addresses). moosk.bin = objcopy -O binary of this ELF. */
ENTRY(_mb_entry)

SECTIONS
{
    . = 0x100000;

    .text : {
        KEEP(*(.text.boot)) /* multiboot header + 32-bit long-mode stub */
        *(.text .text.*)
    }

    .rodata : ALIGN(8) {
        *(.rodata .rodata.*)
        . = ALIGN(8);
        __shell_cmds_start = .;
        KEEP(*(.shell_cmds))
        __shell_cmds_end = .;
    }

    .data : ALIGN(8) {
        *(.data .data.*)
        __load_end = .; /* multiboot load_end_addr: file data ends here */
    }

    .bss : ALIGN(8) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(8);
        __bss_end = .; /* multiboot bss_end_addr: qemu zeroes up to here */
    }

    . = ALIGN(16);
    __stack_bottom = .;
    .stack (NOLOAD) : {
        . += 16K;
    }
    __stack_top = .;

    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .comment) }
}
