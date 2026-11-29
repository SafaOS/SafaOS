/* Tell the linker that we want an aarch64 ELF64 output file */
OUTPUT_FORMAT(elf64-littleaarch64)

/*
kboot is defined in src/arch/aarch64/mod.rs in a global_asm block
it eventually calls kstart at src/main.rs
but it has to setup some stuff first unlike x86_64
*/
ENTRY(kboot)


INCLUDE common.ld
