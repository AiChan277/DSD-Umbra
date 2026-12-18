//! Lock-free single-producer single-consumer ring of `f32` samples between the audio prepare
//! thread (T4) and the device callback (T3). Push and pop never allocate, lock or block
//! (HR-02); samples travel as bits in atomics, so no `unsafe` is needed.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

#[derive(Debug)]
pub struct SampleRing {
    buf: Box<[AtomicU32]>,
    /// Total samples written (producer) and read (consumer); the difference is the fill.
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl SampleRing {
    /// A ring holding up to `capacity` samples (allocated here, never in the callback).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            buf: (0..capacity.max(1)).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.head.load(Ordering::Acquire).wrapping_sub(self.tail.load(Ordering::Acquire))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[must_use]
    pub fn free(&self) -> usize {
        self.buf.len() - self.len()
    }

    /// Producer: append as many of `data` as fit; returns the count written.
    pub fn push(&self, data: &[f32]) -> usize {
        let head = self.head.load(Ordering::Relaxed);
        let n =
            data.len().min(self.buf.len() - head.wrapping_sub(self.tail.load(Ordering::Acquire)));
        for (i, v) in data[..n].iter().enumerate() {
            self.buf[(head.wrapping_add(i)) % self.buf.len()].store(v.to_bits(), Ordering::Relaxed);
        }
        self.head.store(head.wrapping_add(n), Ordering::Release);
        n
    }

    /// Consumer: fill `out` from the ring; returns the count read (the rest is untouched).
    pub fn pop(&self, out: &mut [f32]) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        let n = out.len().min(self.head.load(Ordering::Acquire).wrapping_sub(tail));
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = f32::from_bits(
                self.buf[(tail.wrapping_add(i)) % self.buf.len()].load(Ordering::Relaxed),
            );
        }
        self.tail.store(tail.wrapping_add(n), Ordering::Release);
        n
    }

    /// Consumer: drop everything queued (used on seek, from the consumer side only).
    pub fn clear(&self) {
        self.tail.store(self.head.load(Ordering::Acquire), Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_and_keeps_order_across_threads() {
        let ring = std::sync::Arc::new(SampleRing::new(64));
        let r2 = ring.clone();
        let producer = std::thread::spawn(move || {
            let mut next = 0.0_f32;
            while next < 10_000.0 {
                let block: Vec<f32> = (0..7).map(|i| next + i as f32).collect();
                let n = r2.push(&block);
                next += n as f32;
                std::thread::yield_now();
            }
        });
        let mut expect = 0.0_f32;
        let mut out = [0.0_f32; 5];
        while expect < 10_000.0 {
            let n = ring.pop(&mut out);
            for v in &out[..n] {
                assert_eq!(*v, expect);
                expect += 1.0;
            }
        }
        assert!(producer.join().is_ok());
    }
}
