#[cfg(test)]
mod tests;

use core::fmt::Debug;
use core::ops::{Deref, DerefMut};
use core::pin::Pin;
use core::task;

use crate::sync::atomic::{self, AtomicU32, Ordering};

use crate::sync::cell::{ConstPtr, MutPtr, UnsafeCell};
use crate::sync::hint;
use crate::sync::{IntSpinLock, WaitList, WaitQueue, Waiter};

const EXCLUSIVE: u32 = 1 << 31;
const WAITERS: u32 = 1 << 30;

#[cfg(not(loom))]
const SPINS: usize = 100;

#[cfg(loom)]
const SPINS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RwLockEntry {
    Reader,
    Writer,
    ExLock,
    SharedLock,
}

/// An Async Fair RwLock (multiple readers, single writer) implementation.
pub struct RwLock<T> {
    data: UnsafeCell<T>,
    state: AtomicU32,
    list: IntSpinLock<WaitList<RwLockEntry>>,
}

impl<T> WaitQueue for RwLock<T> {
    type Entry = RwLockEntry;
    fn enqueue(&self, _: Pin<&mut Waiter<Self>>, _: &mut task::Context) {
        unreachable!("RwLock shouldn't re-enqueue in a different queue")
    }

    #[inline(always)]
    fn reenqueue(&self, waiter: Pin<&mut Waiter<Self>>, cx: &mut task::Context) {
        unsafe {
            let mut list = self.list.lock();
            if let Some(entry) = waiter.dequeued_entry()
                && (*entry == RwLockEntry::SharedLock || *entry == RwLockEntry::ExLock)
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
            if entry.is_some_and(|e| *e == RwLockEntry::Reader || *e == RwLockEntry::Writer) {
                return;
            }

            let mut list = self.list.lock();

            // Safety: If Waiter was enqueued we hold lock, else we have muttable access to the waiter.
            let is_shared = *waiter.entry() == RwLockEntry::SharedLock;
            let is_ex = *waiter.entry() == RwLockEntry::ExLock;

            // Safety: Waiter is enqueued and we hold lock on queue so it cannot be dequeued.
            if waiter.is_enqueued() {
                list.remove(waiter);
            }

            if is_ex {
                self.unlock::<true>(Some(&mut list))
            } else if is_shared {
                self.unlock::<false>(Some(&mut list))
            }
        }
    }
}

unsafe impl<T: Send> Send for RwLock<T> {}
unsafe impl<T: Send> Sync for RwLock<T> {}
impl<T> RwLock<T> {
    #[cfg(not(loom))]
    /// Constructs a new RwLock.
    pub const fn new(data: T) -> Self {
        Self {
            state: AtomicU32::new(0),
            list: IntSpinLock::new(WaitList::new()),
            data: UnsafeCell::new(data),
        }
    }

    #[cfg(loom)]
    /// Constructs a new Mutex.
    pub fn new(data: T) -> Self {
        Self {
            state: AtomicU32::new(0),
            list: IntSpinLock::new(WaitList::new()),
            data: UnsafeCell::new(data),
        }
    }

    fn try_acquire_spin<const EX: bool>(&self) -> bool {
        for _ in 0..SPINS {
            let state_was = self.state.load(Ordering::Relaxed);
            let is_free = if EX {
                state_was == 0
            } else {
                // If there is anybody waiting we should also be waiting
                state_was & (EXCLUSIVE | WAITERS) == 0
            };

            if is_free {
                let new_value = if EX { EXCLUSIVE } else { state_was + 1 };
                assert!(
                    EX || (new_value & (EXCLUSIVE | WAITERS)) == 0,
                    "Too many readers"
                );
                if self
                    .state
                    .compare_exchange(state_was, new_value, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
                {
                    return true;
                }
            }

            hint::spin_loop();
        }

        false
    }

    fn try_acquire_quick<const EX: bool>(&self) -> bool {
        if EX {
            self.state
                .compare_exchange(0, EXCLUSIVE, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        } else {
            let mut state = self.state.load(Ordering::Relaxed);
            loop {
                // We check for the waiting bit for fairness.
                if state & (EXCLUSIVE | WAITERS) != 0 {
                    break false;
                }

                // NOR exclusive nor waiters or set so adding one here
                match self.state.compare_exchange_weak(
                    state,
                    state + 1,
                    Ordering::Acquire,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break true,
                    Err(e) => state = e,
                }

                hint::spin_loop();
            }
        }
    }

    #[inline(always)]
    unsafe fn unlock<const EX: bool>(&self, list: Option<&mut WaitList<RwLockEntry>>) {
        if EX {
            // This means there are people waiting
            if self
                .state
                .compare_exchange(EXCLUSIVE, 0, Ordering::Release, Ordering::Relaxed)
                .is_ok()
            {
                return;
            }
        } else {
            // If WAITERS was set aint no one getting a lock until we manually unset it.
            let state_was = self.state.fetch_sub(1, Ordering::Release);

            if state_was != (WAITERS | 1) {
                return;
            }

            atomic::fence(Ordering::Acquire);
        }

        let mut guard = list.is_none().then(|| self.list.lock());
        let list = list.or_else(|| guard.as_deref_mut()).unwrap();

        let (is_exclusive, amount) = match list.front() {
            Some(RwLockEntry::Writer) => (true, 1),
            Some(RwLockEntry::Reader) => (
                false,
                list.iter_entries()
                    .take_while(|e| **e == RwLockEntry::Reader)
                    .count(),
            ),
            None => (false, 0),
            _ => unreachable!(),
        };

        if !is_exclusive && amount != 0 {
            self.state.fetch_add(amount as u32, Ordering::Relaxed);
        }

        if !EX && is_exclusive && amount != 0 {
            self.state.fetch_or(EXCLUSIVE, Ordering::Relaxed);
        }

        let mut to_remove = 0;
        if list.len() - amount == 0 {
            to_remove |= WAITERS;
        }

        if EX && !is_exclusive {
            to_remove |= EXCLUSIVE;
        }

        // Release here should publish all the changes?
        self.state.fetch_and(!to_remove, Ordering::Release);

        // Give each of them a lock state so that a drop will know to unlock in case of early drops
        if !is_exclusive {
            list.try_wake_n(amount, |e| {
                debug_assert_eq!(*e, RwLockEntry::Reader, "???");
                *e = RwLockEntry::SharedLock;
                true
            });
        } else {
            list.wake_one(|e| {
                debug_assert_eq!(*e, RwLockEntry::Writer, "???");
                *e = RwLockEntry::ExLock
            });
        }
    }

    fn poll_lock<'a, const EX: bool>(
        &'a self,
        waiter: Pin<&mut Waiter<'a, Self>>,
        cx: &mut task::Context,
    ) -> task::Poll<()> {
        let Some(entry) = waiter.dequeued_entry() else {
            // Re-enqueue the waiter in case of a waker change
            waiter.enqueue(cx, self);
            return task::Poll::Pending;
        };

        // Safety: Waiter isn't enqueued.
        if *entry == RwLockEntry::ExLock
            || *entry == RwLockEntry::SharedLock
            || self.try_acquire_spin::<EX>()
        {
            return task::Poll::Ready(());
        }

        let mut guard = self.list.lock();
        let state_was = self.state.fetch_or(WAITERS, Ordering::Acquire);
        if state_was == 0 {
            // WAITERS bit means no one locks, so only we can change that, and also it is only set with a lock on queue...
            self.state
                .store(if EX { EXCLUSIVE } else { 1 }, Ordering::Release);
            return task::Poll::Ready(());
        }

        if !EX
            && (state_was & (EXCLUSIVE | WAITERS)) == 0
            && self
                .state
                .compare_exchange(
                    state_was | WAITERS,
                    state_was + 1,
                    Ordering::Acquire,
                    Ordering::Relaxed,
                )
                .is_ok()
        {
            return task::Poll::Ready(());
        }
        unsafe { guard.enqueue(waiter, cx) };
        task::Poll::Pending
    }

    #[inline(always)]
    unsafe fn make_write_guard_unchecked(&self) -> RwLockWriteGuard<'_, T> {
        RwLockWriteGuard {
            _lock: UnlockOnDrop(self),
            data: self.data.get_mut(),
        }
    }

    #[inline(always)]
    unsafe fn make_read_guard_unchecked(&self) -> RwLockReadGuard<'_, T> {
        RwLockReadGuard {
            _lock: UnlockOnDrop(self),
            data: self.data.get(),
        }
    }

    /// Returns a [`PendingRwLock`] future that acquires a [`RwLockWriteGuard`] when polled.
    #[inline(always)]
    pub fn write(&self) -> PendingRwLock<'_, T, true> {
        PendingRwLock {
            waiter: Waiter::new(RwLockEntry::Writer).with_queue(self),
        }
    }

    /// Returns a [`PendingRwLock`] future that acquires a [`RwLockReadGuard`] when polled.
    #[inline(always)]
    pub fn read(&self) -> PendingRwLock<'_, T, false> {
        PendingRwLock {
            waiter: Waiter::new(RwLockEntry::Reader).with_queue(self),
        }
    }

    /// Attempts to get a write guard otherwise returns None, doesn't block
    pub fn try_write(&self) -> Option<RwLockWriteGuard<'_, T>> {
        if self.try_acquire_quick::<true>() {
            unsafe { Some(self.make_write_guard_unchecked()) }
        } else {
            None
        }
    }

    /// Attempts to get a write guard otherwise returns None, doesn't block
    pub fn try_read(&self) -> Option<RwLockReadGuard<'_, T>> {
        if self.try_acquire_quick::<false>() {
            unsafe { Some(self.make_read_guard_unchecked()) }
        } else {
            None
        }
    }
}

struct UnlockOnDrop<'a, T, const EX: bool>(&'a RwLock<T>);
impl<'a, T, const EX: bool> Drop for UnlockOnDrop<'a, T, EX> {
    fn drop(&mut self) {
        unsafe {
            self.0.unlock::<EX>(None);
        }
    }
}

/// Represents an exclusive write guard for a [`RwLock`]::write operation.
#[must_use = "if unused, the `RwLock` will immediately unlock"]
pub struct RwLockWriteGuard<'a, T> {
    data: MutPtr<T>,
    /// NOTE: This must be dropped last for loom to not complain(and to not muttable pointer alias).
    _lock: UnlockOnDrop<'a, T, true>,
}

unsafe impl<'a, T: Send> Send for RwLockWriteGuard<'a, T> {}
unsafe impl<'a, T: Sync> Sync for RwLockWriteGuard<'a, T> {}

impl<'a, T: Debug> Debug for RwLockWriteGuard<'a, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        (&**self).fmt(f)
    }
}

/// Represents a shared read guard for a [`RwLock`]::read operation.
#[must_use = "if unused, the `RwLock` will immediately unlock"]
pub struct RwLockReadGuard<'a, T> {
    data: ConstPtr<T>,
    /// NOTE: This must be dropped last for loom to not complain(and to not muttable pointer alias).
    _lock: UnlockOnDrop<'a, T, false>,
}

unsafe impl<'a, T: Send> Send for RwLockReadGuard<'a, T> {}
unsafe impl<'a, T: Sync> Sync for RwLockReadGuard<'a, T> {}

impl<'a, T: Debug> Debug for RwLockReadGuard<'a, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        (&**self).fmt(f)
    }
}

impl<'a, T> Deref for RwLockReadGuard<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        unsafe { self.data.deref() }
    }
}

impl<'a, T> Deref for RwLockWriteGuard<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        unsafe { self.data.deref() }
    }
}

impl<'a, T> DerefMut for RwLockWriteGuard<'a, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { self.data.deref() }
    }
}

/// A future that will acquire a [`RwLock`] once `.await`ed
pub struct PendingRwLock<'a, T, const EX: bool> {
    waiter: Waiter<'a, RwLock<T>>,
}

impl<'a, T, const EX: bool> PendingRwLock<'a, T, EX> {
    fn poll_inner<O>(
        mut self: Pin<&mut Self>,
        cx: &mut task::Context<'_>,
        guard: impl FnOnce(&'a RwLock<T>) -> O,
    ) -> task::Poll<O> {
        let rw_lock = self.waiter.queue().expect("poll() called after Ready");

        let waiter = unsafe { self.as_mut().map_unchecked_mut(|s| &mut s.waiter) };

        match rw_lock.poll_lock::<EX>(waiter, cx) {
            task::Poll::Ready(()) => unsafe {
                let waiter_ref = &mut self.get_unchecked_mut().waiter;
                // Set it to empty so Drop doesn't move lock
                // Safety: poll_lock makes sure waiter isn't enqueued so it is okay to move and forget about contents.
                let waiter = core::mem::replace(waiter_ref, Waiter::new(RwLockEntry::Writer));
                core::mem::forget(waiter);

                task::Poll::Ready(guard(rw_lock))
            },
            task::Poll::Pending => task::Poll::Pending,
        }
    }
}

impl<'a, T> Future for PendingRwLock<'a, T, true> {
    type Output = RwLockWriteGuard<'a, T>;
    fn poll(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> task::Poll<Self::Output> {
        self.poll_inner(cx, |rw| unsafe { rw.make_write_guard_unchecked() })
    }
}

impl<'a, T> Future for PendingRwLock<'a, T, false> {
    type Output = RwLockReadGuard<'a, T>;
    fn poll(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> task::Poll<Self::Output> {
        self.poll_inner(cx, |rw| unsafe { rw.make_read_guard_unchecked() })
    }
}
