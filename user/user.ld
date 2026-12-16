/* userspace ELFs: position independent (ET_DYN), linked at base 0; the
 * loader places the image at the platform's user base and applies the
 * R_*_RELATIVE relocations from .rela.dyn itself (no dynamic linker, no
 * DT_NEEDED). The stack is provided by the kernel below 0x10000000 of the
 * load base.
 * Every segment starts on a 16 KiB boundary (the host runner's page size,
 * the largest one moosk supports): no host page then ever holds pages of
 * two segments with different permissions, and overlapping PT_LOADs can
 * never share a page (the loader maps whole pages with one prot per page).
 * The dynamic sections are named explicitly so the linker cannot place
 * them as orphans in the middle of another segment's page. */
ENTRY(_start)
SECTIONS
{
    . = 0;

    .text : ALIGN(0x4000) {
        *(.text.init)
        *(.text .text.*)
    }

    . = ALIGN(0x4000);
    .dynsym : { *(.dynsym) }
    .dynstr : { *(.dynstr) }
    .hash : { *(.hash) }
    .gnu.hash : { *(.gnu.hash) }
    .rela.dyn : { *(.rela.dyn) }
    .rodata : {
        *(.rodata .rodata.*)
        *(.srodata .srodata.*)
    }

    . = ALIGN(0x4000);
    .dynamic : { *(.dynamic) }

    . = ALIGN(0x4000);
    .data : {
        *(.data.rel.ro) *(.data.rel.ro.*)
        *(.sdata .sdata.*)
        *(.data .data.*)
    }

    . = ALIGN(0x4000);
    .bss (NOLOAD) : {
        *(.sbss .sbss.*)
        *(.bss .bss.*)
    }

    /DISCARD/ : {
        *(.eh_frame .eh_frame_hdr)
        *(.comment)
        *(.note*)
        *(.interp)
    }
}
