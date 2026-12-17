//! An implementation of a slab allocator based on Solaris.

use core::{alloc::Layout, cell::SyncUnsafeCell, ptr::NonNull};

use crate::{
    mem::{pmm::INI_PMM, vmm::INI_VMM},
    oninit,
};

use libakernel::export;
pub use libakernel::slab::*;

/// The slab cache of slab caches.
#[export]
static ROOT_SLAB_CACHE: SlabCache = SlabCache::new(
    &"/SlabCache",
    Layout::new::<SlabCache>(),
    None,
    None,
    SCacheFlags::empty(),
);

/// The slab cache of indirect slabs metadata.
///
/// TODO: Link this up with [`ROOT_SLAB_CACHE`]?
#[export]
static INDIRECT_SLAB_CACHE: SyncUnsafeCell<SlabCache> = SyncUnsafeCell::new(SlabCache::new(
    &"/SlabIndirect",
    Layout::new::<IndirectSlab>(),
    Some(indirect_slab_init),
    None,
    SCacheFlags::NO_INDIRECT,
));

#[repr(transparent)]
struct TempMag(SyncUnsafeCell<Option<NonNull<SlabCache>>>);
unsafe impl Send for TempMag {}
unsafe impl Sync for TempMag {}

/// The magazine cache is a cache of N magazine caches, where N is the number of CPUs.
///
/// It isn't really correctly statically initialized.

#[export]
static PERCPU_MAGAZINE_CACHE: TempMag = TempMag(SyncUnsafeCell::new(None));

#[export]
static MAGAZINE_CACHE: SyncUnsafeCell<SlabCache> = SyncUnsafeCell::new(SlabCache::new(
    &"/MagazineCache",
    Layout::new::<Magazine>(),
    Some(magazine_init),
    None,
    SCacheFlags::NO_MAGAZINES.union(SCacheFlags::NO_INDIRECT),
));

oninit::define_routine! {
    /// The essentials required for a slab allocator to function.
    pub unsafe fn INI_SLAB = with INI_PMM || {};
    /// Initializes the Slab Allocator.
    ///
    /// Using it before that isn't exactly UB.
    unsafe fn INIT_SLAB_ALLOCATOR = with INI_SLAB, INI_VMM || {
        unsafe {
            init();
        }
    };
}

#[macro_export]
// TODO: we cannot use libakernel::slab::quick_slab because of the need to run the INI_SLAB
macro_rules! __quick_slab {
    ($name:literal, $ty:ident, $layout:expr, $on_init_name:ident) => {
        use crate::mem::slab::INI_SLAB;
        crate::oninit::define! {
            pub(super) unsafe static $on_init_name: crate::mem::slab::SlabCacheRef = with INI_SLAB || {
                crate::mem::slab::slab_cache_create(
                        &$name,
                        $layout,
                        None,
                        None,
                        crate::mem::slab::SCacheFlags::empty(),
                    )
                    .expect("Failed to create Slab Cache for VMAs")
            };
        }

        #[derive(Debug, Clone, Copy)]
        struct $ty;
        impl $ty {
            fn __slab() -> &'static crate::mem::slab::SlabCacheRef {
                &*$on_init_name
            }
        }

        mod __priv {
            use core::alloc::{AllocError, Allocator, AllocatorClone, Layout};
            use core::ptr::NonNull;
            use super::*;
            unsafe impl Allocator for $ty {
                fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
                    _ = layout;
                    Self::__slab().allocate().map_err(|_| AllocError)
                }

                unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
                    let expected: Layout = $layout;
                    assert!(
                        layout.size() <= expected.size(),
                        "Layout: {layout:?} is too big for: {expected:?}",
                    );

                    assert!(
                        layout.align() <= expected.align(),
                        "Layout: {layout:?} alignment doesn't match: {expected:?}",
                    );
                    Self::__slab().free(ptr);
                }
            }

            unsafe impl AllocatorClone for $ty {}
        }
    };
}

pub use __quick_slab as quick_slab;
