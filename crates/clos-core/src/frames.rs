//! Bitmap allocator for physical page frames.

/// Size of a physical frame in bytes.
pub const FRAME_SIZE: u64 = 4096;

const BITS: usize = u64::BITS as usize;

/// Why a frame could not be returned to the allocator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeError {
    /// The frame is not RAM that this allocator owns.
    NotManaged,
    /// The frame was already free.
    DoubleFree,
}

/// Tracks frames by number, where frame `n` starts at `n * FRAME_SIZE`.
///
/// Two bits per frame: whether the allocator owns it at all, and whether it is
/// free right now. Frames start out unowned until [`add_range`] adds them.
///
/// [`add_range`]: FrameBitmap::add_range
pub struct FrameBitmap<'a> {
    managed: &'a mut [u64],
    free: &'a mut [u64],
    frames: usize,
    total: usize,
    available: usize,
    /// No word below this index has a free frame.
    first_candidate: usize,
}

impl<'a> FrameBitmap<'a> {
    /// Number of `u64` words of storage needed to track `frames` frames.
    pub const fn storage_words(frames: usize) -> usize {
        frames.div_ceil(BITS) * 2
    }

    /// Creates an allocator that owns no memory yet.
    ///
    /// # Panics
    ///
    /// If `storage` is smaller than [`storage_words`](Self::storage_words).
    pub fn new(storage: &'a mut [u64], frames: usize) -> Self {
        let words = frames.div_ceil(BITS);
        assert!(storage.len() >= words * 2, "frame bitmap storage too small");
        storage.fill(0);
        let (managed, rest) = storage.split_at_mut(words);
        Self {
            managed,
            free: &mut rest[..words],
            frames,
            total: 0,
            available: 0,
            first_candidate: 0,
        }
    }

    /// Hands the frames `start..start + count` over to the allocator. Frames
    /// beyond the tracked range or already owned are ignored.
    pub fn add_range(&mut self, start: usize, count: usize) {
        let end = start.saturating_add(count).min(self.frames);
        for frame in start..end {
            let (word, bit) = position(frame);
            if self.managed[word] & bit == 0 {
                self.managed[word] |= bit;
                self.free[word] |= bit;
                self.total += 1;
                self.available += 1;
            }
        }
        self.first_candidate = 0;
    }

    /// Marks owned frames as in use, for memory that already holds data.
    pub fn reserve_range(&mut self, start: usize, count: usize) {
        let end = start.saturating_add(count).min(self.frames);
        for frame in start..end {
            let (word, bit) = position(frame);
            if self.free[word] & bit != 0 {
                self.free[word] &= !bit;
                self.available -= 1;
            }
        }
    }

    /// Takes the lowest free frame.
    pub fn allocate(&mut self) -> Option<usize> {
        let word = (self.first_candidate..self.free.len()).find(|&word| self.free[word] != 0)?;
        let bit = self.free[word].trailing_zeros() as usize;
        self.free[word] &= !(1 << bit);
        self.available -= 1;
        self.first_candidate = word;
        Some(word * BITS + bit)
    }

    /// Takes `count` consecutive frames and returns the first one.
    pub fn allocate_contiguous(&mut self, count: usize) -> Option<usize> {
        if count == 0 || count > self.available {
            return None;
        }
        let mut run = 0;
        let mut frame = self.first_candidate * BITS;
        while frame < self.frames {
            let (word, bit) = position(frame);
            if self.free[word] == 0 && frame.is_multiple_of(BITS) {
                run = 0;
                frame += BITS;
                continue;
            }
            run = if self.free[word] & bit != 0 {
                run + 1
            } else {
                0
            };
            frame += 1;
            if run == count {
                let start = frame - count;
                self.reserve_range(start, count);
                return Some(start);
            }
        }
        None
    }

    /// Returns a frame obtained from this allocator.
    pub fn free(&mut self, frame: usize) -> Result<(), FreeError> {
        if frame >= self.frames {
            return Err(FreeError::NotManaged);
        }
        let (word, bit) = position(frame);
        if self.managed[word] & bit == 0 {
            return Err(FreeError::NotManaged);
        }
        if self.free[word] & bit != 0 {
            return Err(FreeError::DoubleFree);
        }
        self.free[word] |= bit;
        self.available += 1;
        self.first_candidate = self.first_candidate.min(word);
        Ok(())
    }

    /// Frames owned by the allocator, used or not.
    pub fn total(&self) -> usize {
        self.total
    }

    /// Frames that can still be allocated.
    pub fn available(&self) -> usize {
        self.available
    }
}

const fn position(frame: usize) -> (usize, u64) {
    (frame / BITS, 1 << (frame % BITS))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage(frames: usize) -> Vec<u64> {
        // Garbage on purpose: the allocator must not trust its storage.
        vec![u64::MAX; FrameBitmap::storage_words(frames)]
    }

    #[test]
    fn owns_nothing_until_told_so() {
        let mut storage = storage(200);
        let mut frames = FrameBitmap::new(&mut storage, 200);
        assert_eq!(frames.total(), 0);
        assert_eq!(frames.allocate(), None);
        assert_eq!(frames.allocate_contiguous(1), None);
    }

    #[test]
    fn allocates_every_frame_exactly_once() {
        let mut storage = storage(300);
        let mut frames = FrameBitmap::new(&mut storage, 300);
        frames.add_range(10, 100);
        frames.add_range(150, 100);
        let mut seen = Vec::new();
        while let Some(frame) = frames.allocate() {
            seen.push(frame);
        }
        let expected: Vec<usize> = (10..110).chain(150..250).collect();
        assert_eq!(seen, expected);
        assert_eq!(frames.available(), 0);
    }

    #[test]
    fn overlapping_ranges_are_counted_once() {
        let mut storage = storage(64);
        let mut frames = FrameBitmap::new(&mut storage, 64);
        frames.add_range(0, 20);
        frames.add_range(10, 20);
        assert_eq!(frames.total(), 30);
    }

    #[test]
    fn ranges_are_clamped_to_the_tracked_frames() {
        let mut storage = storage(70);
        let mut frames = FrameBitmap::new(&mut storage, 70);
        frames.add_range(60, usize::MAX);
        assert_eq!(frames.total(), 10);
        frames.reserve_range(65, usize::MAX);
        assert_eq!(frames.available(), 5);
    }

    #[test]
    fn freed_frames_are_reused_lowest_first() {
        let mut storage = storage(256);
        let mut frames = FrameBitmap::new(&mut storage, 256);
        frames.add_range(0, 256);
        for _ in 0..200 {
            frames.allocate().unwrap();
        }
        frames.free(5).unwrap();
        frames.free(130).unwrap();
        assert_eq!(frames.allocate(), Some(5));
        assert_eq!(frames.allocate(), Some(130));
        assert_eq!(frames.allocate(), Some(200));
    }

    #[test]
    fn invalid_frees_are_rejected() {
        let mut storage = storage(128);
        let mut frames = FrameBitmap::new(&mut storage, 128);
        frames.add_range(0, 64);
        let frame = frames.allocate().unwrap();
        assert_eq!(frames.free(frame), Ok(()));
        assert_eq!(frames.free(frame), Err(FreeError::DoubleFree));
        assert_eq!(frames.free(100), Err(FreeError::NotManaged));
        assert_eq!(frames.free(1000), Err(FreeError::NotManaged));
        assert_eq!(frames.available(), 64);
    }

    #[test]
    fn contiguous_runs_skip_holes_and_cross_words() {
        let mut storage = storage(400);
        let mut frames = FrameBitmap::new(&mut storage, 400);
        frames.add_range(0, 50);
        frames.add_range(60, 200);
        assert_eq!(frames.allocate_contiguous(100), Some(60));
        assert_eq!(frames.allocate_contiguous(50), Some(0));
        assert_eq!(frames.allocate_contiguous(101), None);
        assert_eq!(frames.allocate_contiguous(100), Some(160));
        assert_eq!(frames.available(), 0);
    }

    #[test]
    fn contiguous_run_does_not_bridge_an_empty_word() {
        let mut storage = storage(256);
        let mut frames = FrameBitmap::new(&mut storage, 256);
        frames.add_range(32, 32);
        frames.add_range(128, 32);
        assert_eq!(frames.allocate_contiguous(33), None);
        assert_eq!(frames.allocate_contiguous(32), Some(32));
    }
}
