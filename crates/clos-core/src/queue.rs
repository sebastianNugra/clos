//! Lock-free byte queue between one producer and one consumer.

use core::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};

/// Carries bytes from an interrupt handler to the main loop.
///
/// Safe to call from any context, but only correct with a single producer and
/// a single consumer. Holds at most `N - 1` bytes; new bytes are dropped, and
/// counted, while it is full.
pub struct ByteQueue<const N: usize> {
    bytes: [AtomicU8; N],
    /// Next slot to read. Written by the consumer only.
    head: AtomicUsize,
    /// Next slot to write. Written by the producer only.
    tail: AtomicUsize,
    dropped: AtomicU32,
}

impl<const N: usize> ByteQueue<N> {
    pub const fn new() -> Self {
        assert!(N >= 2);
        Self {
            bytes: [const { AtomicU8::new(0) }; N],
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            dropped: AtomicU32::new(0),
        }
    }

    /// Adds a byte. Returns `false` if the queue was full.
    pub fn push(&self, byte: u8) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let next = (tail + 1) % N;
        if next == self.head.load(Ordering::Acquire) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        self.bytes[tail].store(byte, Ordering::Relaxed);
        self.tail.store(next, Ordering::Release);
        true
    }

    /// Takes the oldest byte.
    pub fn pop(&self) -> Option<u8> {
        let head = self.head.load(Ordering::Relaxed);
        if head == self.tail.load(Ordering::Acquire) {
            return None;
        }
        let byte = self.bytes[head].load(Ordering::Relaxed);
        self.head.store((head + 1) % N, Ordering::Release);
        Some(byte)
    }

    pub fn is_empty(&self) -> bool {
        self.head.load(Ordering::Acquire) == self.tail.load(Ordering::Acquire)
    }

    /// Bytes lost so far because the queue was full.
    pub fn dropped(&self) -> u32 {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl<const N: usize> Default for ByteQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_first_in_first_out_across_the_wrap() {
        let queue = ByteQueue::<4>::new();
        for round in 0..10u8 {
            assert!(queue.push(round));
            assert!(queue.push(round + 100));
            assert_eq!(queue.pop(), Some(round));
            assert_eq!(queue.pop(), Some(round + 100));
            assert_eq!(queue.pop(), None);
        }
    }

    #[test]
    fn drops_new_bytes_when_full() {
        let queue = ByteQueue::<4>::new();
        assert!((1..=3).all(|byte| queue.push(byte)));
        assert!(!queue.push(4));
        assert_eq!(queue.dropped(), 1);
        assert_eq!(
            [queue.pop(), queue.pop(), queue.pop()],
            [Some(1), Some(2), Some(3)]
        );
        assert!(queue.is_empty());
    }

    #[test]
    fn survives_concurrent_use() {
        let queue = ByteQueue::<16>::new();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for value in 0..50_000u32 {
                    while !queue.push(value as u8) {
                        std::hint::spin_loop();
                    }
                }
            });
            for value in 0..50_000u32 {
                let byte = loop {
                    match queue.pop() {
                        Some(byte) => break byte,
                        None => std::hint::spin_loop(),
                    }
                };
                assert_eq!(byte, value as u8);
            }
        });
    }
}
