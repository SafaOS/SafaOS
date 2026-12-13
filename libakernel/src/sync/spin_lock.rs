use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use core::{
    fmt::Debug,
    ops::{Deref, DerefMut},
    ptr::NonNull,
};

#[derive(Debug)]
#[repr(transparent)]
pub struct SpinLockRaw(AtomicBool);

impl SpinLockRaw {
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    #[allow(unused)]
    #[inline(always)]
    /// Attempts to acquire a primitive SpinLock, returns true if the lock was acquired.
    pub fn try_lock(&self) -> bool {
        self.0
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }

    #[allow(unused)]
    /// Attempts to acquire a primitive SpinLock
    ///
    /// may do a false failure use [`Self::try_lock`].
    #[inline(always)]
    pub fn try_lock_weak(&self) -> bool {
        self.0
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }

    #[cfg(not(target_arch = "aarch64"))]
    /// Spins until it acquires the SpinLock.
    pub fn spin_lock(&self) {
        while !self.try_lock_weak() {
            while self.0.load(Ordering::Relaxed) {
                core::hint::spin_loop();
            }
        }
    }

    #[cfg(target_arch = "aarch64")]
    /// Spins until it acquires the SpinLock.
    pub fn spin_lock(&self) {
        loop {
            if self.try_lock() {
                return;
            }

            unsafe {
                core::arch::asm!(
                    // Wait for events (sev)
                    "wfe",
                    options(nostack),
                );
            }
        }
    }

    /// Unlocks a Spinlock acquired by the current CPU.
    pub unsafe fn unlock(&self) {
        self.0.store(false, Ordering::Release);
        #[cfg(target_arch = "aarch64")]
        unsafe {
            // Sets event register to 1 which wakes wfe
            // wfe wakes immediately if event register is already 1 before clearing it
            core::arch::asm!("sev", options(nostack))
        };
    }
}

/// A Guard to the underlying value of a SpinLock that ensures the SpinLock won't be unlocked until it is dropped
pub struct SpinLockGuardImpl<'a, T> {
    lock: &'a IntSpinLockImpl<T>,
    data: NonNull<T>,
}

impl<'a, T: Debug> Debug for SpinLockGuardImpl<'a, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        (&**self).fmt(f)
    }
}

impl<'a, T> Drop for SpinLockGuardImpl<'a, T> {
    fn drop(&mut self) {
        unsafe { self.lock.inner.unlock() };
    }
}

impl<'a, T> Deref for SpinLockGuardImpl<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        unsafe { self.data.as_ref() }
    }
}

impl<'a, T> DerefMut for SpinLockGuardImpl<'a, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { self.data.as_mut() }
    }
}

#[repr(C)]
#[derive(Debug)]
/// A SpinLock that is not guraanteed to `lock()` and to `unlock()` while interrupts are disabled unlike [`SpinLockIrq`].
///
/// An interrupt SpinLock may deadlock if it was taken again from an interrupted context.
pub struct IntSpinLockImpl<T> {
    data: UnsafeCell<T>,
    inner: SpinLockRaw,
}

unsafe impl<T: Send> Sync for IntSpinLockImpl<T> {}
unsafe impl<T: Send> Send for IntSpinLockImpl<T> {}

impl<T> IntSpinLockImpl<T> {
    pub const fn new(data: T) -> Self {
        Self {
            inner: SpinLockRaw::new(),
            data: UnsafeCell::new(data),
        }
    }

    #[inline(always)]
    pub const fn get(&self) -> *mut T {
        self.data.get()
    }

    #[inline(always)]
    pub const fn get_mut(&mut self) -> &mut T {
        self.data.get_mut()
    }

    #[inline(always)]
    pub fn lock<'s>(&'s self) -> SpinLockGuardImpl<'s, T> {
        self.inner.spin_lock();
        SpinLockGuardImpl {
            lock: self,
            data: unsafe { NonNull::new_unchecked(self.get()) },
        }
    }

    #[inline(always)]
    pub unsafe fn force_unlock(&self) {
        unsafe { self.inner.unlock() };
    }
}

// We need to mock SpinLock for loom to work properly to test other sync primitives.
#[cfg(not(loom))]
mod exports {
    pub use super::IntSpinLockImpl as IntSpinLock;
    pub use super::SpinLockGuardImpl as SpinLockGuard;
}

#[cfg(loom)]
mod exports {
    use core::ops::{Deref, DerefMut};
    // Cannot directly E
    #[derive(Debug)]
    pub struct MockSpinLock<T>(loom::sync::Mutex<T>);
    #[derive(Debug)]
    pub struct MockSpinLockGuard<'a, T>(loom::sync::MutexGuard<'a, T>);

    impl<T> MockSpinLock<T> {
        pub fn new(data: T) -> Self {
            Self(loom::sync::Mutex::new(data))
        }

        #[inline(always)]
        pub fn get_mut(&mut self) -> &mut T {
            self.0.get_mut().expect("UB poision")
        }

        #[inline(always)]
        pub fn lock<'s>(&'s self) -> MockSpinLockGuard<'s, T> {
            MockSpinLockGuard(self.0.lock().expect("UB poision"))
        }
    }

    impl<'a, T> Deref for MockSpinLockGuard<'a, T> {
        type Target = T;
        fn deref(&self) -> &Self::Target {
            &*self.0
        }
    }

    impl<'a, T> DerefMut for MockSpinLockGuard<'a, T> {
        fn deref_mut(&mut self) -> &mut Self::Target {
            &mut *self.0
        }
    }

    pub use MockSpinLock as IntSpinLock;
    pub use MockSpinLockGuard as SpinLockGuard;
}

pub use exports::*;
