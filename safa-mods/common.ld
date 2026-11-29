ENTRY(_module_start)

PHDRS
{
    text    PT_LOAD FLAGS(5);
    rodata  PT_LOAD FLAGS(5);
    data    PT_LOAD FLAGS(6);
}

SECTIONS
{
    . = 0;


    section_text_begin = .;
    .text : {
        *(.text .text.*)
    } :text
    section_text_end = .;

    /* Move to the next memory page for .rodata */
    . = ALIGN(CONSTANT(MAXPAGESIZE));

    section_rodata_begin = .;
    .rodata : {
        *(.rodata .rodata.*)
    } :rodata
    section_rodata_end = .;

    . = ALIGN(16);
    section_got_begin = .;
    .got : {
        *(.got .got.*)
    } :rodata
    section_got_end = .;

    /* Move to the next memory page for .data */
    . = ALIGN(CONSTANT(MAXPAGESIZE));

    section_data_begin = .;
    .data : {
        *(.data .data.*)
        KEEP(*(.oninit))

        . = ALIGN(16);
        section_oninit_f_begin = .;
        *(.oninit.initializers.base)
        *(.oninit.initializers)
        section_oninit_f_end = .;
    } :data

    .bss : {
        *(.bss .bss.*)
        *(COMMON)
    } :data

    /* Discard .note.* and .eh_frame* since they may cause issues on some hosts. */
    /DISCARD/ : {
        *(.eh_frame*)
        *(.note .note.*)
    }


    . = ALIGN(16);
    .exportsym : {
        KEEP(*(.exportsym))
    } :rodata

    .exportstr : {
        KEEP(*(.exportstr))
    } :rodata


    . = ALIGN(CONSTANT(MAXPAGESIZE));
    .dynamic : {
        KEEP(*(.dynamic))
    } :NONE

    .dynsym : {
        *(.dynsym)
    } :NONE

    .dynstr : {
        *(.dynstr)
    } :NONE

    .rela.dyn : {
        *(.rela.dyn .rela.dyn*)
    } :NONE

    .rel.dyn : {
        *(.rel.dyn .rel.dyn*)
    } :NONE
}
