use core::{
    marker::{PhantomData, PhantomPinned},
    pin::Pin,
    ptr::NonNull,
    task::{Context, Waker},
};

use crate::sync::atomic::{AtomicU8, Ordering};
use crate::{
    collections::{LList, LListNode},
    sync::cell::UnsafeCell,
};

struct NodeIter<E> {
    current: Option<NonNull<LListNode<()>>>,
    _p: PhantomData<Option<NonNull<WaiterNode<E>>>>,
}

impl<E> Iterator for NodeIter<E> {
    type Item = NonNull<WaiterNode<E>>;
    fn next(&mut self) -> Option<Self::Item> {
        let current = self.current;
        if let Some(curr) = current {
            self.current = unsafe { curr.as_ref().peek_next() };
        }

        current.map(|c| c.cast())
    }
}

#[derive(Debug)]
#[repr(C)]
/// A Generic linked-list of [`Waiter`].
/// used to implement a [`WaitQueue`].
pub struct WaitList<E = ()> {
    llist: LList<()>,
    len: usize,
    _p: PhantomData<E>,
}

impl<E> WaitList<E> {
    pub const fn new() -> Self {
        Self {
            llist: LList::new(),
            len: 0,
            _p: PhantomData,
        }
    }

    /// Returns whether the list has any waiters
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub const fn len(&self) -> usize {
        self.len
    }

    unsafe fn iter_nodes(&self) -> NodeIter<E> {
        NodeIter {
            current: self.llist.peek_head(),
            _p: PhantomData,
        }
    }

    #[inline(always)]
    /// Returns a FIFO iterator over all the enqueued entries within the list
    pub fn iter_entries(&self) -> impl Iterator<Item = &E> {
        unsafe { self.iter_nodes() }.map(|n| unsafe { n.as_ref().entry.as_ref_unchecked() })
    }

    #[inline(always)]
    /// Returns the first entry in the list if any
    pub fn front(&self) -> Option<&E> {
        self.iter_entries().next()
    }

    /// Safety: `node_ptr` must be in the list and would no longer be in the list afterwards.
    unsafe fn remove_inner(&mut self, node_ptr: NonNull<WaiterNode<E>>, wake: bool) {
        let node = unsafe { node_ptr.as_ref() };

        unsafe { self.llist.remove_ptr(node_ptr.cast()) };
        let waker_ptr = node.waker.get_mut();
        let waker = unsafe { waker_ptr.deref() }
            .take()
            .expect("If enqueued should have a waker");

        drop(waker_ptr);
        node.state.store(STATE_DEQUEUED, Ordering::Release);
        if wake {
            waker.wake();
        }

        self.len -= 1;
    }

    /// Removes a waiter from the list.
    ///
    /// # Safety: `waiter.is_enqueued()` must be true and the waiter must be enrolled in this list.
    pub unsafe fn remove<Q: WaitQueue<Entry = E>>(&mut self, waiter: Pin<&mut Waiter<Q>>) {
        unsafe { self.remove_inner(NonNull::from_ref(&waiter.node), false) }
    }

    /// Enrolls a waiter in this list making `waiter.is_enqueued()=true`, and setting a waker for it.
    ///
    /// Safety: Waiter must not be enrolled in this list or another
    pub unsafe fn enqueue<Q: WaitQueue<Entry = E>>(
        &mut self,
        waiter: Pin<&mut Waiter<Q>>,
        cx: &mut Context,
    ) {
        waiter.node.state.store(STATE_ENQUEUED, Ordering::Release);

        let waker = waiter.node.waker.get_mut();
        let waker = unsafe { waker.deref() };

        *waker = Some(cx.waker().clone());

        let ptr = NonNull::from_ref(&waiter.node);
        unsafe { self.llist.push_ptr_back(ptr.cast()) };
        self.len += 1;
    }

    /// Safety: Waiter must already be enrolled in this list
    pub unsafe fn reenqueue<Q: WaitQueue<Entry = E>>(
        &mut self,
        waiter: Pin<&mut Waiter<Q>>,
        cx: &mut Context,
    ) {
        let waker = waiter.node.waker.get_mut();
        let waker = unsafe { waker.deref() };

        if waker.as_ref().is_none_or(|w| !cx.waker().will_wake(w)) {
            *waker = Some(cx.waker().clone());
        }
    }

    /// Attempts to wake at most n waiters if `with_each` returns true, dequeuing them.
    pub fn try_wake_n(&mut self, n: usize, mut with_each: impl FnMut(&mut E) -> bool) -> usize {
        self.try_wake_n_inner(n, |w| (with_each(w), true))
    }

    /// Attempts to wake at most n waiters while `with_each` returns true, dequeuing them.
    pub fn try_wake_while(
        &mut self,
        max: usize,
        mut with_each: impl FnMut(&mut E) -> bool,
    ) -> usize {
        self.try_wake_n_inner(max, |w| {
            let results = with_each(w);
            (results, results)
        })
    }

    #[inline(always)]
    fn try_wake_n_inner(
        &mut self,
        n: usize,
        mut with_each: impl FnMut(&mut E) -> (bool, bool),
    ) -> usize {
        let mut woke = 0;
        let mut nodes = unsafe { self.iter_nodes() };
        while let Some(node_ptr) = nodes.next()
            && woke < n
        {
            unsafe {
                let node = node_ptr.as_ref();

                let (should_wake, continu) = with_each(&mut *node.entry.get());
                if should_wake {
                    // Safety: node_ptr isn't accessed after this.
                    self.remove_inner(node_ptr, true);
                    // -> no longer in the list cannot read it anymore
                    woke += 1;
                }

                if !continu {
                    break;
                }
            }
        }
        woke
    }
    /// Attempts to wake at most one waiters executing `with` on it, dequeuing it.
    pub fn wake_one(&mut self, with: impl Fn(&mut E)) -> bool {
        self.try_wake_n(1, |r| {
            with(r);
            true
        }) == 1
    }
}

/// A queue that a [`Waiter`] can enroll itself in until an event happens and such.
///
/// The underlying logic for the waiters list is in the [`WaitList`].
///
/// Currently the puropse of this trait is to provide the [`WaitQueue::remove`] function and [`WaitQueue::Entry`] so that the [`Waiter`].
pub trait WaitQueue {
    type Entry;
    /// Enqueues a waiter into the queue when it is dequeued it would be remove
    fn enqueue(&self, waiter: Pin<&mut Waiter<Self>>, cx: &mut Context);
    fn reenqueue(&self, mut waiter: Pin<&mut Waiter<Self>>, cx: &mut Context) {
        self.remove(waiter.as_mut());
        self.enqueue(waiter, cx);
    }
    fn will_enqueue(&self, other: &Self) -> bool {
        core::ptr::eq(self, other)
    }

    /// Should verify that the waiter is in the queue.
    fn remove(&self, waiter: Pin<&mut Waiter<Self>>);
}

const STATE_DEQUEUED: u8 = 0;
const STATE_ENQUEUED: u8 = 1;

#[repr(C)]
struct WaiterNode<E> {
    // Using core::cell in both of these because the crate::sync::UnsafeCell API doesn't provide access for our usecase/may have additional properities.
    llist_node: core::cell::UnsafeCell<LListNode<()>>,
    waker: UnsafeCell<Option<Waker>>,
    entry: core::cell::UnsafeCell<E>,
    state: AtomicU8,
    __pin: PhantomPinned,
}

/// A waiter in a [`WaitQueue`].
pub struct Waiter<'a, Q: WaitQueue + ?Sized> {
    node: WaiterNode<Q::Entry>,
    queue: Option<&'a Q>,
}

unsafe impl<'a, Q: WaitQueue + ?Sized> Send for Waiter<'a, Q> where Q::Entry: Send {}
unsafe impl<'a, Q: WaitQueue + ?Sized> Sync for Waiter<'a, Q> where Q::Entry: Sync {}

impl<'a, Q: WaitQueue + ?Sized> Waiter<'a, Q> {
    #[cfg(not(loom))]
    pub const fn new(entry: Q::Entry) -> Self {
        Self {
            node: WaiterNode {
                llist_node: core::cell::UnsafeCell::new(LListNode::new(())),
                waker: UnsafeCell::new(None),
                state: AtomicU8::new(STATE_DEQUEUED),
                entry: core::cell::UnsafeCell::new(entry),
                __pin: PhantomPinned,
            },
            queue: None,
        }
    }

    #[cfg(loom)]
    pub fn new(entry: Q::Entry) -> Self {
        Self {
            node: WaiterNode {
                llist_node: core::cell::UnsafeCell::new(LListNode::new(())),
                waker: UnsafeCell::new(None),
                state: AtomicU8::new(STATE_DEQUEUED),
                entry: core::cell::UnsafeCell::new(entry),
                __pin: PhantomPinned,
            },
            queue: None,
        }
    }

    pub const fn queue(&self) -> Option<&'a Q> {
        self.queue
    }

    pub const fn with_queue(mut self, q: &'a Q) -> Self {
        self.queue = Some(q);
        self
    }

    #[inline(always)]
    pub fn enqueue(mut self: Pin<&mut Self>, cx: &mut Context, to: &'a Q) {
        // Safety: TODO
        unsafe {
            let queue = &mut self.as_mut().get_unchecked_mut().queue;
            if let Some(old) = queue.replace(to) {
                if !old.will_enqueue(to) {
                    old.remove(self.as_mut());
                    to.enqueue(self, cx)
                } else {
                    to.reenqueue(self, cx);
                }
            } else {
                to.enqueue(self, cx)
            }
        };
    }

    #[inline(always)]
    /// Safety: Must not be enqueued in a queue or the queue must not write the entry.
    pub unsafe fn entry(&self) -> &Q::Entry {
        unsafe { &*self.node.entry.get() }
    }

    /// Returns a reference to the entry only if we are currently dequeued.
    pub fn dequeued_entry(&self) -> Option<&Q::Entry> {
        if !self.is_enqueued() {
            // Safety: The state shouldn't change to enqueued without a call to [`Self::enqueue`] first.
            Some(unsafe { self.entry() })
        } else {
            None
        }
    }

    #[inline(always)]
    /// Safety: Must not be enqueued in a queue or the queue must not do reads/writes on the entry.
    pub unsafe fn entry_mut(&mut self) -> &mut Q::Entry {
        unsafe { &mut *self.node.entry.get() }
    }

    #[inline(always)]
    /// Guranteed to never return true if it returned false before a call to [`Self::enqueue`].
    pub fn is_enqueued(&self) -> bool {
        self.node.state.load(Ordering::Acquire) == STATE_ENQUEUED
    }
}

impl<'a, Q: WaitQueue + ?Sized> Drop for Waiter<'a, Q> {
    fn drop(&mut self) {
        if let Some(list) = self.queue.take() {
            // Safety: Only way to enqueue this is if it was already Pin
            unsafe { list.remove(Pin::new_unchecked(self)) };
        }
    }
}
