/* Tell the linker that we want an x86_64 ELF64 output file */
OUTPUT_FORMAT(elf64-x86-64)

/* entry point at src/main.rs */
ENTRY(kboot)

INCLUDE common.ld
