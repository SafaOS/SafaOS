use core::{
    fmt::Debug,
    ops::{Deref, DerefMut},
    pin::Pin,
    task,
};

use crate::sync::hint;

use crate::sync::atomic::{AtomicU8, Ordering};
use crate::sync::{WaitList, WaitQueue, Waiter, cell::UnsafeCell};
use crate::{sync::IntSpinLock, sync::cell::MutPtr};

#[cfg(test)]
mod tests;

const LOCKED: u8 = 0b01;
const WAITERS: u8 = 0b10;

const SPINS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MutexEntry {
    Empty,
    Lock,
}

/// An Async Fair Mutex (single writer) implementation.
pub struct Mutex<T> {
    data: UnsafeCell<T>,
    state: AtomicU8,
    list: IntSpinLock<WaitList<MutexEntry>>,
}

impl<T> WaitQueue for Mutex<T> {
    type Entry = MutexEntry;
    fn enqueue(&self, _: Pin<&mut Waiter<Self>>, _: &mut task::Context) {
        unreachable!("Mutex shouldn't be re-enqueue in a different mutex")
    }

    #[inline(always)]
    // Logic for re-enqueue
    fn reenqueue(&self, waiter: Pin<&mut Waiter<Self>>, cx: &mut task::Context) {
        unsafe {
            let mut list = self.list.lock();
            if let Some(entry) = waiter.dequeued_entry()
                && (*entry == MutexEntry::Lock)
            {
                // If we have a new waker but we are supposed to be awake.
                cx.waker().wake_by_ref()
            } else {
                list.reenqueue(waiter, cx);
            }
        }
    }
    #[inline(always)]
    fn remove(&self, waiter: Pin<&mut Waiter<Self>>) {
        unsafe {
            let entry = waiter.dequeued_entry();

            // Neither is it enqueued nor does it have a lock.
            if entry == Some(&MutexEntry::Empty) {
                return;
            }

            let mut list = self.list.lock();
            // Safety: If Waiter was enqueued we hold lock, else we have muttable access to the waiter.
            let had_lock = *waiter.entry() == MutexEntry::Lock;

            // Safety: Waiter is enqueued and we hold lock on queue so it cannot be dequeued.
            if waiter.is_enqueued() {
                list.remove(waiter);
            }

            // We have a lock, give it to next waiter or release if none.
            if had_lock && !list.wake_one(|e| *e = MutexEntry::Lock) {
                self.state.store(0, Ordering::Release);
            }
        }
    }
}

impl<T> Mutex<T> {
    #[cfg(not(loom))]
    /// Constructs a new Mutex.
    pub const fn new(data: T) -> Self {
        Self {
            data: UnsafeCell::new(data),
            state: AtomicU8::new(0),
            list: IntSpinLock::new(WaitList::new()),
        }
    }

    #[cfg(loom)]
    /// Constructs a new Mutex.
    pub fn new(data: T) -> Self {
        Self {
            data: UnsafeCell::new(data),
            state: AtomicU8::new(0),
            list: IntSpinLock::new(WaitList::new()),
        }
    }

    fn try_acquire_lock(&self) -> bool {
        for _ in 0..SPINS {
            let state_was = self.state.load(Ordering::Relaxed);
            if state_was & LOCKED == 0
                && (self.state.fetch_or(LOCKED, Ordering::Acquire) & LOCKED) == 0
            {
                return true;
            }

            hint::spin_loop();
        }

        false
    }

    /// Forces unlock a mutex even if we don't hold guard.
    ///
    /// Safety: There shouldn't be any reachable mutex guards.
    pub unsafe fn force_unlock(&self) {
        // If this fails there are waiters.
        if self
            .state
            .compare_exchange(LOCKED, 0, Ordering::Release, Ordering::Relaxed)
            .is_ok()
        {
            return;
        }

        let mut guard = self.list.lock();
        if !guard.wake_one(|e| *e = MutexEntry::Lock) {
            self.state.store(0, Ordering::Release);
        }
    }

    fn poll_lock<'a>(
        &'a self,
        waiter: Pin<&mut Waiter<'a, Self>>,
        cx: &mut task::Context,
    ) -> task::Poll<()> {
        let Some(entry) = waiter.dequeued_entry() else {
            waiter.enqueue(cx, self);
            return task::Poll::Pending;
        };

        // Safety: Waiter isn't enqueued.
        if *entry == MutexEntry::Lock || self.try_acquire_lock() {
            return task::Poll::Ready(());
        }

        let state_was = self.state.fetch_or(LOCKED | WAITERS, Ordering::Acquire);
        let mut guard = self.list.lock();
        if (state_was & LOCKED) == 0 || self.state.fetch_or(LOCKED, Ordering::Acquire) & LOCKED == 0
        {
            if guard.is_empty() {
                self.state.fetch_and(!WAITERS, Ordering::Release);
            }
            return task::Poll::Ready(());
        }
        unsafe { guard.enqueue(waiter, cx) };
        task::Poll::Pending
    }

    unsafe fn make_guard_unchecked(&self) -> MutexGuard<'_, T> {
        MutexGuard {
            _lock: UnlockOnDrop(self),
            data: self.data.get_mut(),
        }
    }

    /// Returns a [`Lock`] future that acquires a MutexGuard when polled.
    #[inline(always)]
    pub fn lock(&self) -> Lock<'_, T> {
        Lock {
            waiter: Waiter::new(MutexEntry::Empty).with_queue(self),
        }
    }
}

/// Represents a MutexGuard for a [`Mutex`]::lock operation.
#[must_use = "if unused, the `Mutex` will immediately unlock"]
pub struct MutexGuard<'a, T> {
    data: MutPtr<T>,
    /// NOTE: This must be dropped last for loom to not complain(and to not muttable pointer alias).
    _lock: UnlockOnDrop<'a, T>,
}

unsafe impl<'a, T: Send> Send for MutexGuard<'a, T> {}
unsafe impl<'a, T: Sync> Sync for MutexGuard<'a, T> {}

impl<'a, T: Debug> Debug for MutexGuard<'a, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        (&**self).fmt(f)
    }
}

struct UnlockOnDrop<'a, T>(&'a Mutex<T>);
impl<'a, T> Drop for UnlockOnDrop<'a, T> {
    fn drop(&mut self) {
        unsafe {
            self.0.force_unlock();
        }
    }
}

impl<'a, T> Deref for MutexGuard<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        unsafe { self.data.deref() }
    }
}

impl<'a, T> DerefMut for MutexGuard<'a, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { self.data.deref() }
    }
}

pin_project_lite::pin_project! {
    /// A future that will acquire mutex once `.await`ed
    pub struct Lock<'a, T> {
        #[pin]
        waiter: Waiter<'a, Mutex<T>>,
    }
}

unsafe impl<T: Send> Send for Mutex<T> {}
unsafe impl<T: Send> Sync for Mutex<T> {}

impl<'a, T> Future for Lock<'a, T> {
    type Output = MutexGuard<'a, T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> task::Poll<Self::Output> {
        let mutex = self.waiter.queue().expect("poll() called after Ready");

        let waiter = self.as_mut().project().waiter;

        match mutex.poll_lock(waiter, cx) {
            task::Poll::Ready(()) => unsafe {
                let waiter_ref = &mut self.get_unchecked_mut().waiter;
                // Set it to empty so Drop doesn't move lock
                // Safety: poll_lock makes sure waiter isn't enqueued so it is okay to move and forget about contents.
                let waiter = core::mem::replace(waiter_ref, Waiter::new(MutexEntry::Empty));
                core::mem::forget(waiter);

                task::Poll::Ready(mutex.make_guard_unchecked())
            },
            task::Poll::Pending => task::Poll::Pending,
        }
    }
}
