/* Memory layout: the boot sector loads the game image to $10000. */
ENTRY(_start)
SECTIONS
{
    . = 0x10000;
    .text : { *(.text.start) *(.text*) *(.rodata*) }
    .data : { *(.data*) }
    . = ALIGN(4);
    __later_start = .;
    .later : { *(.later*) }
    __later_end = .;
    . = ALIGN(8192); /* the last 8 KB from the disk go up to here */
    __bss_start = .;
    .bss : { *(.bss*) *(COMMON) }
    . = ALIGN(4);
    __bss_end = .;
    __stack_top = 0x0FFF00;
    /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}
