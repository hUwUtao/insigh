//! Wait-free single-producer / single-consumer ring buffer for `Copy` elements.
//!
//! Head and tail indices sit on separate 128-byte aligned cache lines to avoid
//! false sharing (including adjacent-line hardware prefetchers). Both ends cache
//! the remote index locally so cross-core atomic loads happen only when the ring
//! appears full (producer) or empty (consumer).

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[repr(align(128))]
struct CachePadded<T>(T);

struct RingInner<T: Copy> {
    mask: usize,
    buf: Box<[UnsafeCell<MaybeUninit<T>>]>,
    write_idx: CachePadded<AtomicUsize>,
    read_idx: CachePadded<AtomicUsize>,
    dropped: CachePadded<AtomicUsize>,
}

// SAFETY: Access to slots is strictly partitioned by `write_idx` (producer)
// and `read_idx` (consumer) with Acquire/Release synchronization.
unsafe impl<T: Copy + Send> Sync for RingInner<T> {}
unsafe impl<T: Copy + Send> Send for RingInner<T> {}

/// Producer half of a wait-free SPSC ring buffer.
pub struct Producer<T: Copy> {
    inner: Arc<RingInner<T>>,
    cached_read: usize,
    local_write: usize,
}

/// Consumer half of a wait-free SPSC ring buffer.
pub struct Consumer<T: Copy> {
    inner: Arc<RingInner<T>>,
    cached_write: usize,
    local_read: usize,
}

/// Create a new SPSC ring buffer whose capacity is rounded up to the next power of two.
/// Minimum capacity is 2.
pub fn ring<T: Copy + Send>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let cap = capacity.max(2).next_power_of_two();
    let mut buf = Vec::with_capacity(cap);
    for _ in 0..cap {
        buf.push(UnsafeCell::new(MaybeUninit::uninit()));
    }
    let inner = Arc::new(RingInner {
        mask: cap - 1,
        buf: buf.into_boxed_slice(),
        write_idx: CachePadded(AtomicUsize::new(0)),
        read_idx: CachePadded(AtomicUsize::new(0)),
        dropped: CachePadded(AtomicUsize::new(0)),
    });
    (
        Producer {
            inner: Arc::clone(&inner),
            cached_read: 0,
            local_write: 0,
        },
        Consumer {
            inner,
            cached_write: 0,
            local_read: 0,
        },
    )
}

impl<T: Copy> Producer<T> {
    /// Ring capacity in elements.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.inner.mask + 1
    }

    /// Number of elements dropped due to overflow since creation.
    #[inline]
    pub fn dropped(&self) -> usize {
        self.inner.dropped.0.load(Ordering::Relaxed)
    }

    /// Reset the dropped-element counter.
    #[inline]
    pub fn reset_dropped(&self) {
        self.inner.dropped.0.store(0, Ordering::Relaxed);
    }

    /// Wait-free push of a single element. Returns `true` if pushed, `false` if full.
    #[inline]
    pub fn push(&mut self, value: T) -> bool {
        let cap = self.capacity();
        let write = self.local_write;
        if write.wrapping_sub(self.cached_read) >= cap {
            self.cached_read = self.inner.read_idx.0.load(Ordering::Acquire);
            if write.wrapping_sub(self.cached_read) >= cap {
                self.inner.dropped.0.fetch_add(1, Ordering::Relaxed);
                return false;
            }
        }
        let idx = write & self.inner.mask;
        // SAFETY: `idx` is owned exclusively by the producer until `write_idx` advances.
        unsafe {
            (*self.inner.buf[idx].get()).write(value);
        }
        let next = write.wrapping_add(1);
        self.local_write = next;
        self.inner.write_idx.0.store(next, Ordering::Release);
        true
    }

    /// Wait-free batch push. Copies as many elements as fit (at most two `memcpy` calls),
    /// counts any dropped elements, and returns the number actually written.
    #[inline]
    pub fn push_slice(&mut self, src: &[T]) -> usize {
        if src.is_empty() {
            return 0;
        }
        let cap = self.capacity();
        let write = self.local_write;
        let mut avail = cap.saturating_sub(write.wrapping_sub(self.cached_read));
        if avail < src.len() {
            self.cached_read = self.inner.read_idx.0.load(Ordering::Acquire);
            avail = cap.saturating_sub(write.wrapping_sub(self.cached_read));
        }
        let n = src.len().min(avail);
        if n < src.len() {
            self.inner
                .dropped
                .0
                .fetch_add(src.len() - n, Ordering::Relaxed);
        }
        if n == 0 {
            return 0;
        }
        let start = write & self.inner.mask;
        let first = n.min(cap - start);
        let second = n - first;
        let base = self.inner.buf.as_ptr() as *mut T;
        // SAFETY: `Copy` elements, ranges `[start..start+first)` and `[0..second)`
        // are exclusively owned by the producer and do not overlap `src`.
        unsafe {
            ptr::copy_nonoverlapping(src.as_ptr(), base.add(start), first);
            if second > 0 {
                ptr::copy_nonoverlapping(src.as_ptr().add(first), base, second);
            }
        }
        let next = write.wrapping_add(n);
        self.local_write = next;
        self.inner.write_idx.0.store(next, Ordering::Release);
        n
    }
}

impl<T: Copy> Consumer<T> {
    /// Ring capacity in elements.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.inner.mask + 1
    }

    /// Number of elements dropped due to overflow since creation.
    #[inline]
    pub fn dropped(&self) -> usize {
        self.inner.dropped.0.load(Ordering::Relaxed)
    }

    /// Wait-free pop of a single element.
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        let read = self.local_read;
        if read == self.cached_write {
            self.cached_write = self.inner.write_idx.0.load(Ordering::Acquire);
            if read == self.cached_write {
                return None;
            }
        }
        let idx = read & self.inner.mask;
        // SAFETY: `idx` was initialized by the producer before `write_idx` was released.
        let value = unsafe { (*self.inner.buf[idx].get()).assume_init_read() };
        let next = read.wrapping_add(1);
        self.local_read = next;
        self.inner.read_idx.0.store(next, Ordering::Release);
        Some(value)
    }

    /// Wait-free batch pop into `dst`. Returns the number of elements copied.
    #[inline]
    pub fn pop_slice(&mut self, dst: &mut [T]) -> usize {
        if dst.is_empty() {
            return 0;
        }
        let read = self.local_read;
        let mut avail = self.cached_write.wrapping_sub(read);
        if avail < dst.len() {
            self.cached_write = self.inner.write_idx.0.load(Ordering::Acquire);
            avail = self.cached_write.wrapping_sub(read);
        }
        let n = dst.len().min(avail);
        if n == 0 {
            return 0;
        }
        let cap = self.capacity();
        let start = read & self.inner.mask;
        let first = n.min(cap - start);
        let second = n - first;
        let base = self.inner.buf.as_ptr() as *const T;
        // SAFETY: Ranges were published by the producer via `Release` store to `write_idx`.
        unsafe {
            ptr::copy_nonoverlapping(base.add(start), dst.as_mut_ptr(), first);
            if second > 0 {
                ptr::copy_nonoverlapping(base, dst.as_mut_ptr().add(first), second);
            }
        }
        let next = read.wrapping_add(n);
        self.local_read = next;
        self.inner.read_idx.0.store(next, Ordering::Release);
        n
    }

    /// Approximate number of readable elements currently available.
    #[inline]
    pub fn len(&mut self) -> usize {
        self.cached_write = self.inner.write_idx.0.load(Ordering::Acquire);
        self.cached_write.wrapping_sub(self.local_read)
    }

    /// Returns `true` if no elements are currently readable.
    #[inline]
    pub fn is_empty(&mut self) -> bool {
        self.len() == 0
    }
}
