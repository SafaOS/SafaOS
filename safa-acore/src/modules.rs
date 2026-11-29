use core::alloc::Layout;

use alloc::{collections::LinkedList, sync::Arc};
use libakernel::{misc::VirtAddr, oninit, sync::IntSpinLock};

use crate::{
    elf::{self, ElfError, ElfModule},
    logging,
    mem::{alloc::INI_ALLOC, slab, vmm::INI_VMM},
    terminal::TERMINAL_INI,
};

slab::quick_slab!("Module", ModuleAlloc, Layout::new::<Module>(), MODULE_SLAB);

type ArcModule = Arc<Module, ModuleAlloc>;

struct Module {
    elf: ElfModule,
    _dependecies: LinkedList<ArcModule>,
    next: Option<ArcModule>,
}

static MODULE_HEAD: IntSpinLock<Option<ArcModule>> = IntSpinLock::new(None);

oninit::define! {
    unsafe static KERNEL_MODULE: Module = || Module {
            elf: ElfModule::kernel(),
            _dependecies: LinkedList::new(),
            next: None,
    };
}

oninit::define_routine! {
    /// All the initialization routines required to run so that `modules_load` doesn't panick when called from an oninit site
    pub unsafe fn MODULES_INI = with KERNEL_MODULE, MODULE_SLAB, INI_VMM, INI_ALLOC, TERMINAL_INI || {};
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
pub fn module_load<'a>(data: &'a [u8]) -> Result<(), ElfError<'a>> {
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

    if let Some(entry) = elf_module.entry_point() {
        if let Err(e) = unsafe { entry().into_result() } {
            logging::warn!("module", "loading failed with err: {e}, TODO: handle that");
            return Ok(());
        }
    }

    let mut head = MODULE_HEAD.lock();
    let new_head = Arc::new_in(
        Module {
            elf: elf_module,
            _dependecies: dependecies,
            next: core::mem::take(&mut *head),
        },
        ModuleAlloc,
    );

    *head = Some(new_head);
    Ok(())
}
