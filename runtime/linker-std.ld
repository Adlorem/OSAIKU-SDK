/* The layout of linker.ld with room for thread_local! of the standard library.
   src/threads/library.rs gives every thread its copy of what lies between the
   __osaiku_tls_* symbols. */
ENTRY(_start)

PHDRS
{
  text PT_LOAD FLAGS(5);
  rodata PT_LOAD FLAGS(4);
  data PT_LOAD FLAGS(6);
  tls PT_TLS FLAGS(4);
}

SECTIONS
{
  . = 0x4E000000;

  .text : ALIGN(4K) { *(.text .text.*) } :text

  .rodata : ALIGN(4K) {
    *(.rodata .rodata.*)
    . = ALIGN(8);
    *(.got .got.*)
  } :rodata

  .tdata : ALIGN(64) {
    __osaiku_tls_start = .;
    *(.tdata .tdata.*)
    __osaiku_tls_file_end = .;
  } :rodata :tls
  .tbss : { *(.tbss .tbss.*) } :rodata :tls
  __osaiku_tls_align = MAX(ALIGNOF(.tdata), ALIGNOF(.tbss));
  __osaiku_tls_span = ALIGN(ADDR(.tbss) + SIZEOF(.tbss) - ADDR(.tdata), __osaiku_tls_align);
  ASSERT(__osaiku_tls_align <= 64 && __osaiku_tls_span <= 16384, "thread storage is larger than src/threads/library.rs gives")

  . = ALIGN(MAX(., ADDR(.tbss) + SIZEOF(.tbss)), 4K);
  .data : ALIGN(4K) { *(.data .data.*) } :data
  .bss : ALIGN(4K) { *(.bss .bss.*) *(COMMON) } :data

  /DISCARD/ : { *(.eh_frame .eh_frame.* .eh_frame_hdr .gcc_except_table .gcc_except_table.* .comment) }
}
