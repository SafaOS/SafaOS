use core::{
    alloc::{Allocator, Layout},
    ptr::NonNull,
};

use alloc::alloc::AllocError;
use elf::abi::{
    self, DT_REL, DT_RELA, R_AARCH64_ABS64, R_AARCH64_GLOB_DAT, R_AARCH64_RELATIVE, R_X86_64_64,
    R_X86_64_GLOB_DAT, R_X86_64_RELATIVE, STB_WEAK,
};
use libakernel::{
    ffi::{ExportedSym, FFIResult},
    io::IOError,
    misc::{PAGE_SIZE, VirtAddr},
    vmm::{Location, VMMAlloc, VMMAllocError, VMMAllocMode, VMMMFlags},
};
use thiserror::Error;

use crate::{
    logging,
    mem::vmm::{VirtualMemoryManager, copy_to_page_table},
    paging::PageTable,
    symbols::{KERNEL_SYMS, SymFile},
};

pub type ElfFile<'a> = elf::ElfBytes<'a, elf::endian::LittleEndian>;

#[derive(Debug, Error)]
pub enum ElfError<'a> {
    #[error("parse error: {0}")]
    ParseError(#[from] elf::ParseError),
    #[error("mmap error: {0}")]
    MMap(#[from] VMMAllocError),
    #[error("elf symbol {0} not found")]
    SymbolNotFound(&'a str),
}

pub struct ElfModule {
    // TODO: HashMap these?
    exported_symbols: Option<NonNull<[ExportedSym]>>,
    /// Debug symbol table
    symtable: Option<SymFile<'static>>,
    #[allow(unused)]
    // FIXME: use when deallocation modules
    sym_mem: Option<NonNull<[u8]>>,
    entry_point: Option<unsafe extern "C" fn() -> FFIResult<(), IOError>>,
    map_base: VirtAddr,
    map_size: usize,
}

impl ElfModule {
    fn validate_exports(&self) {
        if let Some(syms) = self.exported_symbols {
            for sym in unsafe { syms.as_ref() } {
                let base_addr = VirtAddr::from_ptr(sym.addr);
                assert!(
                    base_addr >= self.map_base && base_addr < self.map_base + self.map_size,
                    "Exported Symbols base: {:?} is out of allowed range: {:?}..{:?}",
                    base_addr,
                    self.map_base,
                    self.map_base + self.map_size
                );

                let name_addr = VirtAddr::from_ptr(sym.name);
                let name_addr_end = name_addr + sym.name_len;

                assert!(
                    name_addr >= self.map_base && name_addr_end <= self.map_base + self.map_size,
                    "Exported Symbols name addr: {:?} is out of allowed range: {:?}..{:?}",
                    name_addr,
                    self.map_base,
                    self.map_base + self.map_size
                );
            }
        }
    }

    pub const fn base(&self) -> VirtAddr {
        self.map_base
    }
    pub const fn end(&self) -> VirtAddr {
        self.map_base + self.map_size
    }
    #[inline(always)]
    /// Returns debug symbol table associated with that module if any
    pub const fn symtab<'s>(&'s self) -> Option<SymFile<'s>> {
        self.symtable
    }

    /// Returns an elf module representing the kernel
    pub fn kernel() -> Self {
        unsafe extern "C" {
            static export_sym_start: u8;
            static export_sym_end: u8;
        }

        let start = unsafe { VirtAddr::from_bits((&export_sym_start as *const u8) as usize) };

        let end = unsafe { VirtAddr::from_bits((&export_sym_end as *const u8) as usize) };

        let slice = NonNull::slice_from_raw_parts(
            unsafe { NonNull::new_unchecked(start.into_ptr::<ExportedSym>()) },
            (end - start) / core::mem::size_of::<ExportedSym>(),
        );

        let module = Self {
            exported_symbols: Some(slice),
            entry_point: None,
            sym_mem: None,
            symtable: *KERNEL_SYMS,
            map_base: VirtAddr::new(usize::MAX / 2),
            map_size: usize::MAX / 2,
        };

        module
    }
    /// Returns the entry point of the module
    pub const fn entry_point(&self) -> Option<unsafe extern "C" fn() -> FFIResult<(), IOError>> {
        self.entry_point
    }

    /// Lookups a given symbol
    ///
    /// If found returns Some(addr).
    ///
    /// Safety: This only may be called as long as the module is still mapped and alive in memory and not corrupted.
    pub unsafe fn lookup_symbol(&self, against: &str) -> Option<VirtAddr> {
        if let Some(syms) = self.exported_symbols {
            unsafe {
                syms.as_ref()
                    .iter()
                    .find(|s| {
                        core::slice::from_raw_parts(s.name as *const u8, s.name_len)
                            == against.as_bytes()
                    })
                    .map(|s| VirtAddr::from_ptr(s.addr))
            }
        } else {
            None
        }
    }
}

unsafe impl Send for ElfModule {}
unsafe impl Sync for ElfModule {}

/// Loads an elf kernel module to a given `mm`.
pub fn module_load<'d>(
    mm: &VirtualMemoryManager,
    data: &'d [u8],
    mut lookup_symbol: impl FnMut(&str) -> Option<VirtAddr>,
) -> Result<ElfModule, ElfError<'d>> {
    let elf = ElfFile::minimal_parse(data)?;
    let (map_base, map_size) = module_map(mm, &elf, data)?;
    // Safety: We mapped from addr to addr+size above and we own it.
    unsafe { do_relocations(map_base, map_size, &elf, &mut lookup_symbol)? };

    let exported_syms = find_syms(&elf, map_base, map_size)?;
    let entry_point = elf.ehdr.e_entry;
    let entry_point = (entry_point != 0).then(|| unsafe {
        core::mem::transmute::<_, unsafe extern "C" fn() -> FFIResult<(), IOError>>(
            VirtAddr::from(entry_point as usize) + map_base,
        )
    });

    let debug_syms = generate_sym_table(&elf, data, map_base, lookup_symbol)?;
    let module = ElfModule {
        exported_symbols: exported_syms,
        sym_mem: debug_syms.map(|s| s.0),
        symtable: debug_syms.map(|s| s.1),
        entry_point,
        map_base,
        map_size,
    };

    module.validate_exports();
    Ok(module)
}

fn generate_sym_table(
    elf: &ElfFile,
    data: &[u8],
    map_base: VirtAddr,
    mut lookup_symbol: impl FnMut(&str) -> Option<VirtAddr>,
) -> Result<Option<(NonNull<[u8]>, SymFile<'static>)>, ElfError<'static>> {
    let shdrs = match elf.section_headers() {
        Some(shdrs) => shdrs,
        None => {
            return Ok(None);
        }
    };

    // Get the symtab header for the symtab. The GABI states there can be zero or one per ELF file.
    let symtab_shdr = match shdrs.iter().find(|shdr| shdr.sh_type == abi::SHT_SYMTAB) {
        Some(shdr) => shdr,
        None => {
            return Ok(None);
        }
    };

    let strtab_shdr = shdrs.get(symtab_shdr.sh_link as usize)?;
    // TODO Fairly unnefficent.
    let Some((symtab, strtab)) = elf.symbol_table()? else {
        return Ok(None);
    };

    let size = 8 + (8 * symtab.len() * 2) + strtab_shdr.sh_size as usize;

    let mut mem = VMMAlloc::new(&".sym")
        .allocate(Layout::new::<u8>().repeat_packed(size).unwrap())
        .map_err(|AllocError| VMMAllocError::OutOfMemory)?;
    // Safety: No one else owns the memory right now.
    let mem_slice = unsafe { mem.as_mut() };
    let (size, reset) = mem_slice.split_at_mut(8);
    let size = bytemuck::cast_mut::<_, u64>(size.as_mut_array::<8>().unwrap());

    *size = symtab.len() as u64;
    let (addresses, rest): (&mut [u8], &mut [u8]) = reset.split_at_mut(8 * symtab.len());
    let addresses = bytemuck::cast_slice_mut::<_, u64>(addresses);

    let (offsets, strings) = rest.split_at_mut(8 * symtab.len());
    let offsets = bytemuck::cast_slice_mut::<_, u64>(offsets);

    strings[..strtab_shdr.sh_size as usize].copy_from_slice(
        &data[strtab_shdr.sh_offset as usize
            ..(strtab_shdr.sh_offset + strtab_shdr.sh_size) as usize],
    );

    for (i, sym) in symtab
        .iter()
        .filter(|s| ![abi::STT_NOTYPE].contains(&s.st_symtype()))
        .enumerate()
    {
        let value = if sym.is_undefined() {
            lookup_symbol(strtab.get(sym.st_name as usize)?)
                .unwrap_or(VirtAddr::null())
                .raw() as u64
        } else {
            sym.st_value + map_base.raw() as u64
        };
        addresses[i] = value;
        offsets[i] = sym.st_name as u64;
    }

    'sort: loop {
        for i in 0..addresses.len() {
            if addresses
                .get(i + 1)
                .is_some_and(|next| addresses[i] > *next)
            {
                addresses.swap(i + 1, i);
                offsets.swap(i + 1, i);
                continue 'sort;
            }
        }
        break;
    }

    let symfile = unsafe { SymFile::parse(mem.as_ref()).expect("Failed to construct symfile") };
    assert_eq!(symfile.len(), symtab.len(), "Not equal symbols");

    Ok(Some((mem, symfile)))
}
fn find_syms(
    elf: &ElfFile,
    map_base: VirtAddr,
    map_size: usize,
) -> Result<Option<NonNull<[ExportedSym]>>, ElfError<'static>> {
    Ok(elf.section_header_by_name(".exportsym")?.map(|hdr| {
        let addr = VirtAddr::from(hdr.sh_addr as usize) + map_base;
        let size = hdr.sh_size as usize;

        assert!(
            addr >= map_base && addr + size <= map_base + map_size,
            "Exported Symbols Header: {addr:?} is out of allowed range: {map_base:?}..{:?}",
            map_base + map_size
        );
        assert!(
            size.is_multiple_of(size_of::<ExportedSym>()),
            "size: {size} isn't multiple of ExportedSym: {}",
            size_of::<ExportedSym>()
        );

        NonNull::slice_from_raw_parts(
            NonNull::new(addr.into_ptr()).unwrap(),
            size / size_of::<ExportedSym>(),
        )
    }))
}

#[inline(always)]
fn flags_to_mm(elf_flags: u32) -> VMMMFlags {
    let mut results = VMMMFlags::empty();

    if elf_flags & elf::abi::PF_W != 0 {
        results |= VMMMFlags::WRITABLE;
    }

    if elf_flags & elf::abi::PF_X != 0 {
        results |= VMMMFlags::EXECUTABLE;
    }

    results
}

/// Allocates memory for all the elf segments using `allocate_f`.
fn segments_allocate<'c>(
    elf: &ElfFile,
    mut allocate_f: impl FnMut(usize, usize, VMMMFlags) -> Result<(), ElfError<'c>>,
) -> Result<(), ElfError<'c>> {
    let Some(segments) = elf.segments() else {
        return Ok(());
    };

    // ====== Allocate All the segments ====
    for i in 0..segments.len() {
        let curr = segments.get(i)?;
        let prev = (i != 0).then(|| segments.get(i - 1)).transpose()?;

        let prev_end = prev.map_or(0, |prev| {
            (prev.p_vaddr + prev.p_memsz).next_multiple_of(PAGE_SIZE as u64)
        });

        // Non-overlapping base from prev.
        let addr = prev_end.max(crate::misc::to_previous_multiple_of(
            curr.p_vaddr,
            PAGE_SIZE as u64,
        ));
        let end_addr = (curr.p_vaddr + curr.p_memsz).next_multiple_of(PAGE_SIZE as u64);
        let size = end_addr.saturating_sub(addr);

        if size == 0 {
            continue;
        }

        let mut curr_flags = flags_to_mm(curr.p_flags);
        for j in (i + 1)..segments.len() {
            let next = segments.get(j)?;
            if end_addr > next.p_paddr {
                curr_flags |= flags_to_mm(next.p_flags);
            } else {
                break;
            }
        }

        allocate_f(addr as usize, size as usize, curr_flags)?;
    }
    Ok(())
}

/// Loads an `elf` file to `page_table` at base address `base`.
///
///  `elf_data` is the content of the file.
///
/// Safety: Memory to load to must not be accessed by anyone else and must be owned by US.
unsafe fn segments_load(
    page_table: &mut PageTable,
    base: VirtAddr,
    elf: &ElfFile,
    elf_data: &[u8],
) -> Result<(), ElfError<'static>> {
    let Some(segments) = elf.segments() else {
        return Ok(());
    };

    for i in 0..segments.len() {
        let curr = segments.get(i)?;

        let addr = base + curr.p_vaddr as usize;
        let offset = curr.p_offset as usize;
        let size = curr.p_memsz.min(curr.p_filesz) as usize;

        let data = elf_data
            .get(offset..offset + size)
            .ok_or(ElfError::ParseError(elf::ParseError::BadOffset(
                curr.p_offset,
            )))?;

        // Safety: page table is valid because mm is borrowed, we allocated that memory ourselves above so no one should be changing it.
        unsafe { copy_to_page_table(page_table, addr, data) };
    }

    Ok(())
}

/// Maps an elf kernel module to a given `mm`.
///
/// Returns the address and the size of the mapping
pub fn module_map(
    mm: &VirtualMemoryManager,
    elf: &ElfFile,
    elf_data: &[u8],
) -> Result<(VirtAddr, usize), ElfError<'static>> {
    let size = (elf.segments().map_or(0, |segs| {
        segs.iter()
            .map(|s| s.p_vaddr + s.p_memsz)
            .max()
            .unwrap_or(0)
    }) as usize)
        .next_multiple_of(PAGE_SIZE);
    if size == 0 {
        logging::warn!("elf", "Elf Module size is 0");
        return Ok((VirtAddr::null(), 0));
    }
    let base = mm.map_new(
        ".module.elf",
        Location::Fit,
        size,
        VMMMFlags::ZEROED,
        VMMAllocMode::Normal,
    )?;

    segments_allocate(elf, |addr, size, flags| {
        assert!(
            mm.set_page_flags_contiguous(base + addr, size, flags),
            "Nothing should unmap what we just mapped"
        );

        Ok(())
    })?;

    // FIXME: Maybe we should lock here?
    let page_table = unsafe { &mut *mm.table_inner().get() };
    unsafe { segments_load(page_table, base, elf, elf_data)? };
    Ok((base, size))
}

/// Performans relocations for a given elf file
///
/// `lookup_symbol` returns the address of a symbol if found in other objects.
///
/// Safety: We must own all memory from `base` to `base+end`, this is where relocations would be written to.
unsafe fn do_relocations<'f>(
    base: VirtAddr,
    size: usize,
    elf: &ElfFile<'f>,
    mut lookup_symbol: impl FnMut(&str) -> Option<VirtAddr>,
) -> Result<(), ElfError<'f>> {
    let common = elf.find_common_data()?;

    let Some(dyn_sect) = common.dynamic else {
        return Ok(());
    };
    let Some(dynsyms) = common.dynsyms else {
        return Ok(());
    };
    let Some(dynsyms_str) = common.dynsyms_strs else {
        return Ok(());
    };

    let mut rel_iter = None;
    let mut rela_iter = None;

    for d in dyn_sect {
        match d.d_tag {
            DT_REL => {
                let Some(hdr) = elf
                    .section_headers()
                    .and_then(|hdrs| hdrs.iter().find(|hdr| hdr.sh_addr == d.d_ptr()))
                else {
                    continue;
                };

                rel_iter = Some(elf.section_data_as_rels(&hdr)?);
            }

            DT_RELA => {
                let Some(hdr) = elf
                    .section_headers()
                    .and_then(|hdrs| hdrs.iter().find(|hdr| hdr.sh_addr == d.d_ptr()))
                else {
                    continue;
                };

                rela_iter = Some(elf.section_data_as_relas(&hdr)?);
            }

            _ if rel_iter.is_some() && rela_iter.is_some() => {
                break;
            }
            _ => {}
        }
    }

    if let Some(rela_iter) = rela_iter {
        for rela in rela_iter {
            let rela_addr = VirtAddr::from(rela.r_offset as usize);

            let symbol = dynsyms.get(rela.r_sym as usize)?;
            let sym_str = dynsyms_str.get(symbol.st_name as usize)?;
            let sym_addr = if symbol.is_undefined() {
                lookup_symbol(sym_str)
            } else {
                Some(VirtAddr::from(symbol.st_value as usize) + base)
            };

            let compute_sym = || {
                sym_addr
                    .or_else(|| (symbol.st_bind() == STB_WEAK).then_some(VirtAddr::null()))
                    .ok_or(ElfError::SymbolNotFound(sym_str))
            };

            let addended = rela.r_addend as isize;
            let base_addened = base.wrapping_add_signed(addended);
            let sym_addened = compute_sym().map(|s| s.wrapping_add_signed(addended));
            let sym = compute_sym();
            let ptr = (rela_addr + base).into_ptr::<usize>();

            assert!(
                VirtAddr::from_ptr(ptr) >= base
                    && VirtAddr::from_ptr(ptr) + size_of::<usize>() <= base + size,
                "ptr: {ptr:?} is out of range for {base:?}..{:?}",
                base + size
            );
            // Safety: verified above that the pointer is in allowed write range.
            unsafe {
                match rela.r_type {
                    R_X86_64_64 | R_AARCH64_ABS64 => {
                        *ptr = sym_addened?;
                    }
                    R_X86_64_RELATIVE | R_AARCH64_RELATIVE => {
                        *ptr = base_addened;
                    }
                    R_X86_64_GLOB_DAT | R_AARCH64_GLOB_DAT => {
                        *ptr = (sym?).raw();
                    }
                    r => todo!("Implement relocation: {r}"),
                }
            }
        }
    }

    Ok(())
}
