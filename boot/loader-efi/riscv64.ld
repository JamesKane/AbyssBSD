/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * The riscv64 loader, for which there is no built-in UEFI target: a static
 * PIE linked at 0, with room before it for the headers of the PE image that
 * `cargo xtask` makes of it (xtask/src/pe.rs). Each segment is a section
 * there, and the firmware relocates it.
 */
ENTRY(efi_main)

PHDRS
{
    text PT_LOAD FLAGS(5);
    rodata PT_LOAD FLAGS(4);
    data PT_LOAD FLAGS(6);
    dynamic PT_DYNAMIC FLAGS(4);
}

SECTIONS
{
    . = 0x1000;
    .text : { *(.text .text.*) } :text

    . = ALIGN(4096);
    .rodata : { *(.rodata .rodata.* .srodata .srodata.*) } :rodata
    .data.rel.ro : { *(.data.rel.ro .data.rel.ro.*) } :rodata
    .got : { *(.got .got.*) } :rodata
    .rela.dyn : { *(.rela.*) } :rodata
    .dynamic : { *(.dynamic) } :rodata :dynamic
    .dynsym : { *(.dynsym) } :rodata
    .dynstr : { *(.dynstr) } :rodata
    .hash : { *(.hash) } :rodata
    .gnu.hash : { *(.gnu.hash) } :rodata

    . = ALIGN(4096);
    .data : { *(.data .data.* .sdata .sdata.*) } :data
    .bss : { *(.bss .bss.* .sbss .sbss.* COMMON) } :data

    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .interp .comment) }
}
