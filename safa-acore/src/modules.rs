use core::alloc::Layout;

use alloc::{collections::LinkedList, sync::Arc};
use libakernel::{misc::VirtAddr, oninit, sync::IntSpinLock};

use crate::{
    elf::{self, ElfError, ElfModule},
    logging,
    mem::{alloc::INI_ALLOC, slab, vmm::INI_VMM},
    percpu::INI_PERCPU,
    terminal::TERMINAL_INI,
};

slab::quick_slab!("Module", ModuleAlloc, Layout::new::<Module>(), MODULE_SLAB);

type ArcModule = Arc<Module, ModuleAlloc>;

struct Module {
    name: heapless::String<8>,
    elf: ElfModule,
    _dependecies: LinkedList<ArcModule>,
    next: Option<ArcModule>,
}

static MODULE_HEAD: IntSpinLock<Option<ArcModule>> = IntSpinLock::new(None);

oninit::define! {
    unsafe static KERNEL_MODULE: Module = || Module {
            name: heapless::String::try_from("KERNEL").unwrap(),
            elf: ElfModule::kernel(),
            _dependecies: LinkedList::new(),
            next: None,
    };
}

oninit::define_routine! {
    /// All the initialization routines required to run so that `modules_load` doesn't panick when called from an oninit site
    pub unsafe fn MODULES_INI = with KERNEL_MODULE, MODULE_SLAB, INI_VMM, INI_ALLOC, TERMINAL_INI, INI_PERCPU || {};
}

/// Lookups the debug name associated with an address if any
///
/// with_name: fn(module, name), if module=="" it is from the kernel, if name == "" address was not found but associated module was.
pub fn get_name_of_address<R>(
    addr: VirtAddr,
    with_name: impl FnOnce(Option<(&str, VirtAddr)>, &str) -> R,
) -> Option<R> {
    let head = MODULE_HEAD.lock();
    let mut current = head.as_ref();
    while let Some(curr) = current {
        if addr >= curr.elf.base() && addr < curr.elf.end() {
            if let Some(syms) = curr.elf.symtab() {
                if let Some(name) = syms.get_name_of(addr.raw() as u64) {
                    return Some(with_name(Some((&curr.name, curr.elf.base())), name));
                }
            }

            return Some(with_name(Some((&curr.name, curr.elf.base())), ""));
        }
        current = curr.next.as_ref();
    }

    if let Some(syms) = KERNEL_MODULE.elf.symtab() {
        if let Some(name) = syms.get_name_of(addr.raw() as u64) {
            return Some(with_name(None, name));
        }
    }

    None
}

fn lookup_symbol<R>(
    symbol: &str,
    on_found: impl FnOnce(Option<&ArcModule>, VirtAddr) -> R,
) -> Option<R> {
    if let Some(addr) = unsafe { KERNEL_MODULE.elf.lookup_symbol(symbol) } {
        return Some(on_found(None, addr));
    }

    let head = MODULE_HEAD.lock();
    let mut current = head.as_ref();
    while let Some(curr) = current {
        // Safety: if Module is in the list it should be alive and valid.
        if let Some(addr) = unsafe { curr.elf.lookup_symbol(symbol) } {
            return Some(on_found(Some(curr), addr));
        }
        current = curr.next.as_ref();
    }

    None
}

/// Loads a kernel module given it's raw elf bytes.
///
/// Bytes may be deallocated on success.
pub fn module_load<'a>(name: &str, data: &'a [u8]) -> Result<(), ElfError<'a>> {
    let name = heapless::String::<8>::try_from(&name[..name.floor_char_boundary(8)]).unwrap();
    let mut dependecies = LinkedList::new();
    let elf_module = crate::mem::vmm::with_root(|mm| {
        elf::module_load(mm, data, |sym| {
            lookup_symbol(sym, |curr, addr| {
                if let Some(curr) = curr
                    && !dependecies.iter().any(|d| Arc::ptr_eq(d, curr))
                {
                    dependecies.push_back(curr.clone());
                };
                addr
            })
        })
    })?;

    let mut head = MODULE_HEAD.lock();
    let arc_module = Arc::new_in(
        Module {
            name,
            elf: elf_module,
            _dependecies: dependecies,
            next: core::mem::take(&mut *head),
        },
        ModuleAlloc,
    );

    *head = Some(arc_module.clone());
    drop(head);

    if let Some(entry) = arc_module.elf.entry_point() {
        if let Err(e) = unsafe { entry().into_result() } {
            logging::warn!("module", "loading failed with err: {e}, TODO: handle that");
            return Ok(());
        }
    }
    Ok(())
}
