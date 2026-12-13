#[cfg(loom)]
use loom::sync::Arc;
#[cfg(loom)]
use loom::thread;

extern crate std;

use crate::rt::test_util::{block_on, counting, poll_with};

use super::RwLock;
use crate::sync::atomic::AtomicU8;
use core::pin::pin;
use core::task::Poll;
#[cfg(not(loom))]
use std::sync::Arc;
#[cfg(not(loom))]
use std::thread;

use std::boxed::Box;

// WOW this was all accidentally stolen from loom tests! I truly enjoyed this coding session and I'm totally not academically fucked by this y'all!

#[inline]
fn model(f: impl Fn() + Send + Sync + 'static) {
    #[cfg(not(loom))]
    {
        f()
    }
    #[cfg(loom)]
    {
        loom::model(f)
    }
}

#[test]
fn rwlock_read_one() {
    model(|| {
        let lock = Arc::new(RwLock::new(1));
        let c_lock = lock.clone();

        let n = block_on(async { lock.read().await });
        assert_eq!(*n, 1);

        thread::spawn(move || {
            block_on(async {
                let r = c_lock.read().await;
                assert_eq!(*r, 1);
            })
        })
        .join()
        .unwrap();
    });
}

#[test]
fn rwlock_read_two_write_one() {
    model(|| {
        let lock = Arc::new(RwLock::new(1));

        for _ in 0..2 {
            let lock = lock.clone();

            thread::spawn(move || {
                block_on(async {
                    let _l = lock.read().await;

                    thread::yield_now();
                })
            });
        }

        block_on(async {
            let _l = lock.write().await;
            thread::yield_now();
        });
    });
}

#[test]
fn rwlock_write_three() {
    model(|| {
        let lock = Arc::new(RwLock::new(1));

        for _ in 0..2 {
            let lock = lock.clone();
            thread::spawn(move || {
                block_on(async {
                    let _l = lock.write().await;

                    thread::yield_now();
                })
            });
        }

        block_on(async {
            let _l = lock.write().await;
            thread::yield_now();
        });
    });
}

#[test]
fn rwlock_write_then_try_write() {
    model(|| {
        let lock = Arc::new(RwLock::new(1));

        // wOAh I'm truly enlightened after 5 hours of painless coding I CAN SEE WHY THEY CALL IT ASYNC/AWAIT
        // because you async then await!!!
        let _l1 = block_on(async { lock.write().await });

        assert!(matches!(lock.try_write(), None));
    });
}

#[test]
fn rwlock_write_then_try_read() {
    model(|| {
        let lock = Arc::new(RwLock::new(1));

        let _l1 = block_on(async { lock.write().await });

        assert!(matches!(lock.try_read(), None,));
    });
}

#[test]
fn rwlock_read_then_try_write() {
    model(|| {
        let lock = Arc::new(RwLock::new(1));

        let _l1 = block_on(async { lock.write().await });

        assert!(matches!(lock.try_write(), None,));
    });
}

#[test]
fn rwlock_try_read() {
    model(|| {
        let lock = RwLock::new(1);

        match lock.try_read() {
            Some(n) => assert_eq!(*n, 1),
            _ => unreachable!(),
        };
    });
}

#[test]
fn rwlock_write() {
    model(|| {
        let lock = RwLock::new(1);

        let mut n = block_on(async { lock.write().await });
        *n = 2;

        assert!(lock.try_read().is_none());
    });
}

#[test]
fn rwlock_try_write() {
    model(|| {
        let lock = RwLock::new(1);

        let n = block_on(async { lock.read().await });
        assert_eq!(*n, 1);

        assert!(lock.try_write().is_none());
    });
}

// I wrote the rest of these myself...
#[test]
#[should_panic]
fn rwlock_panics_on_repoll() {
    let lock = RwLock::new(1);
    let mut guard = pin!(lock.read());
    _ = poll_with(guard.as_mut(), core::task::Waker::noop());
    _ = poll_with(guard, core::task::Waker::noop());
}

#[test]
fn rwlock_is_fair() {
    model(|| {
        let lock = Arc::new(RwLock::new(2));
        let (c0, waker0) = counting();
        let (_, waker1) = counting();
        let (_, waker3) = counting();

        let read0 = pin!(lock.read());
        let mut write1 = pin!(lock.write());
        let mut write3 = pin!(lock.write());

        let g0 = block_on(read0);
        assert_eq!(*g0, 2);

        let p1 = poll_with(write1.as_mut(), &waker0);
        assert!(p1.is_pending());

        let lock = lock.clone();
        let signal = Arc::new(AtomicU8::new(0));

        let signal2 = signal.clone();
        let t = thread::spawn(move || {
            let mut read2 = pin!(lock.read());
            let p2 = poll_with(read2.as_mut(), &waker1);
            assert!(
                p2.is_pending(),
                "After a write is polled all readers must read"
            );

            signal2.store(1, core::sync::atomic::Ordering::SeqCst);
            thread::yield_now();

            let guard = block_on(read2);
            assert_eq!(*guard, 3);
        });

        while signal.load(core::sync::atomic::Ordering::Acquire) != 1 {
            thread::yield_now();
        }

        let p3 = poll_with(write3.as_mut(), &waker3);
        assert!(p3.is_pending());

        drop(g0);

        assert_eq!(c0.count(), 1);
        assert!(poll_with(write3, &waker3).is_pending());

        let Poll::Ready(mut write) = poll_with(write1, &waker0) else {
            panic!("Lock should move to the next writer");
        };

        *write += 1;
        drop(write);

        t.join().unwrap();
    })
}

#[test]
fn early_writer_drop() {
    model(|| {
        let (c1, waker1) = counting();
        let (c2, waker2) = counting();
        let (c3, waker3) = counting();

        let lock = RwLock::new(2);

        let read_guard = block_on(lock.read());

        let mut pending_write = Box::pin(lock.write());
        assert!(poll_with(pending_write.as_mut(), &waker1).is_pending());

        drop(read_guard);
        assert_eq!(c1.count(), 1, "Writer should wake-up");

        let mut other_read = pin!(lock.read());
        assert!(poll_with(other_read.as_mut(), &waker2).is_pending());

        let mut other_read2 = pin!(lock.read());
        assert!(poll_with(other_read2.as_mut(), &waker3).is_pending());

        drop(pending_write);
        assert_eq!(c2.count(), 1, "Readers should wake-up");
        assert_eq!(c3.count(), 1, "Readers should wake-up");
    });
}

#[test]
fn early_writer_drop2() {
    model(|| {
        let (c1, waker1) = counting();

        let lock = Arc::new(RwLock::new(2));

        let read_guard = block_on(lock.read());

        let mut pending_write = Box::pin(lock.write());
        assert!(poll_with(pending_write.as_mut(), &waker1).is_pending());

        drop(read_guard);
        assert_eq!(c1.count(), 1, "Writer should wake-up");

        let lock = lock.clone();
        let t = thread::spawn(move || {
            let other_read = pin!(lock.read());
            let other_read2 = pin!(lock.read());
            let read1 = block_on(other_read);
            let read2 = block_on(other_read2);
            assert_eq!(*read1, *read2);
        });

        drop(pending_write);
        t.join().unwrap()
    });
}
