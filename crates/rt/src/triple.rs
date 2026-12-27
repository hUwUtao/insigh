//! Wait-free triple buffer for sharing latest POD snapshots across threads.
//!
//! Neither producer nor consumer ever blocks; the consumer always observes the
//! most recently published snapshot (latest-value-wins).

use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const INDEX_MASK: u8 = 0b0011;
const DIRTY_BIT: u8 = 0b0100;

#[repr(align(128))]
struct TripleInner<T> {
    slots: [UnsafeCell<T>; 3],
    /// Low 2 bits: index of the middle (back/exchange) slot (0, 1, or 2).
    /// Bit 2 (`DIRTY_BIT`): set if the producer has published a newer value.
    middle: AtomicU8,
}

// SAFETY: At any moment each of the 3 slots is owned by at most one of:
// producer, consumer, or middle (protected by `swap` with AcqRel).
unsafe impl<T: Send> Sync for TripleInner<T> {}
unsafe impl<T: Send> Send for TripleInner<T> {}

/// Producer handle for a triple buffer.
pub struct TripleProducer<T> {
    inner: Arc<TripleInner<T>>,
    write_idx: u8,
}

/// Consumer handle for a triple buffer.
pub struct TripleConsumer<T> {
    inner: Arc<TripleInner<T>>,
    read_idx: u8,
}

/// Create a new triple buffer initialized with `initial`.
pub fn triple_buffer<T: Clone + Send>(initial: T) -> (TripleProducer<T>, TripleConsumer<T>) {
    let inner = Arc::new(TripleInner {
        slots: [
            UnsafeCell::new(initial.clone()),
            UnsafeCell::new(initial.clone()),
            UnsafeCell::new(initial),
        ],
        middle: AtomicU8::new(1),
    });
    (
        TripleProducer {
            inner: Arc::clone(&inner),
            write_idx: 0,
        },
        TripleConsumer { inner, read_idx: 2 },
    )
}

impl<T> TripleProducer<T> {
    /// Mutable reference to the producer's private staging slot.
    #[inline]
    pub fn input_mut(&mut self) -> &mut T {
        // SAFETY: `write_idx` is exclusively owned by the producer until `publish()`.
        unsafe { &mut *self.inner.slots[self.write_idx as usize].get() }
    }

    /// Publish the current staging slot so the consumer will observe it on its next read.
    #[inline]
    pub fn publish(&mut self) {
        let new_mid = self.write_idx | DIRTY_BIT;
        let old_mid = self.inner.middle.swap(new_mid, Ordering::AcqRel);
        self.write_idx = old_mid & INDEX_MASK;
    }

    /// Convenience: write `value` and publish it.
    #[inline]
    pub fn write(&mut self, value: T) {
        *self.input_mut() = value;
        self.publish();
    }
}

impl<T> TripleConsumer<T> {
    /// Swap in the newest published slot if available. Returns `true` if updated.
    #[inline]
    pub fn update(&mut self) -> bool {
        let cur = self.inner.middle.load(Ordering::Relaxed);
        if (cur & DIRTY_BIT) == 0 {
            return false;
        }
        let old_mid = self.inner.middle.swap(self.read_idx, Ordering::AcqRel);
        self.read_idx = old_mid & INDEX_MASK;
        true
    }

    /// Read the currently held snapshot, updating first if a newer one was published.
    #[inline]
    pub fn read(&mut self) -> &T {
        self.update();
        self.output()
    }

    /// Read the currently held snapshot without checking for updates.
    #[inline]
    pub fn output(&self) -> &T {
        // SAFETY: `read_idx` is exclusively owned by the consumer until the next `update()`.
        unsafe { &*self.inner.slots[self.read_idx as usize].get() }
    }
}
