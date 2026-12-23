/* CLOS kernel image layout.
 *
 * Loaded by Limine in the top 2 GiB of the address space. Every PT_LOAD
 * segment has the narrowest permissions possible (W^X); Limine honours them
 * when it builds the initial page tables and the kernel re-checks them at boot.
 */
OUTPUT_FORMAT(elf64-x86-64)
ENTRY(_start)

PHDRS
{
    limine PT_LOAD FLAGS(6);  /* rw- : boot protocol requests   */
    text   PT_LOAD FLAGS(5);  /* r-x : code                     */
    rodata PT_LOAD FLAGS(4);  /* r-- : constants                */
    data   PT_LOAD FLAGS(6);  /* rw- : data, bss, kernel stack  */
}

SECTIONS
{
    . = 0xffffffff80000000;
    __kernel_start = .;

    .limine_requests : {
        KEEP(*(.limine_requests.start))
        KEEP(*(.limine_requests))
        KEEP(*(.limine_requests.end))
    } :limine

    . = ALIGN(CONSTANT(MAXPAGESIZE));
    .text : {
        __text_start = .;
        *(.text .text.*)
        __text_end = .;
    } :text

    . = ALIGN(CONSTANT(MAXPAGESIZE));
    .rodata : {
        __rodata_start = .;
        *(.rodata .rodata.*)
    } :rodata
    .eh_frame_hdr : { *(.eh_frame_hdr) } :rodata
    .eh_frame : { KEEP(*(.eh_frame)) } :rodata
    __rodata_end = .;

    . = ALIGN(CONSTANT(MAXPAGESIZE));
    .data : {
        __data_start = .;
        *(.data .data.*)
        *(.got .got.*)
    } :data
    .bss : {
        *(.bss .bss.*)
        *(COMMON)
    } :data
    __kernel_end = .;

    /DISCARD/ : { *(.note .note.*) *(.comment) *(.interp) }
}
