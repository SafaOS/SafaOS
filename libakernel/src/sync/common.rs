pub use inner::*;
#[cfg(not(loom))]
mod inner {
    pub mod hint {
        pub use core::hint::spin_loop;
    }

    pub mod atomic {
        pub use core::sync::atomic::*;
    }

    pub mod cell {
        use core::ptr::NonNull;

        #[repr(transparent)]
        #[derive(Debug)]
        /// Wrapper around [`core::cell::UnsafeCell`]
        pub struct UnsafeCell<T: ?Sized>(core::cell::UnsafeCell<T>);
        impl<T> UnsafeCell<T> {
            #[inline(always)]
            pub const fn new(value: T) -> Self {
                Self(core::cell::UnsafeCell::new(value))
            }
        }

        impl<T: ?Sized> UnsafeCell<T> {
            #[inline(always)]
            pub const fn get(&self) -> ConstPtr<T> {
                unsafe { ConstPtr(NonNull::new_unchecked(self.0.get())) }
            }

            #[inline(always)]
            pub const fn get_mut(&self) -> MutPtr<T> {
                unsafe { MutPtr(NonNull::new_unchecked(self.0.get())) }
            }
        }

        #[derive(Debug, Clone, Copy)]
        #[repr(transparent)]
        /// A plain raw muttable pointer *mut T.
        ///
        /// Used to fight loom.
        pub struct MutPtr<T: ?Sized>(NonNull<T>);
        impl<T: ?Sized> MutPtr<T> {
            #[inline(always)]
            /// &mut *T
            pub unsafe fn deref(&self) -> &mut T {
                unsafe { self.0.clone().as_mut() }
            }
        }

        #[derive(Debug, Clone, Copy)]
        #[repr(transparent)]
        /// A plain raw pointer *const T.
        ///
        /// Used to fight loom.
        pub struct ConstPtr<T: ?Sized>(NonNull<T>);
        impl<T: ?Sized> ConstPtr<T> {
            #[inline(always)]
            /// & *T
            pub unsafe fn deref(&self) -> &T {
                unsafe { self.0.as_ref() }
            }
        }
    }

    pub use alloc::sync::Arc;
}

#[cfg(loom)]
mod inner {
    pub mod hint {
        pub use loom::hint::spin_loop;
    }

    pub mod atomic {
        pub use loom::sync::atomic::*;
    }

    pub mod cell {
        pub use loom::cell::*;
    }

    pub use loom::sync::Arc;
}
