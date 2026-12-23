//! Random numbers for cryptography.
//!
//! Every source is mixed into one state with SHA-256. Mixing cannot make things
//! worse, but only a source that is strong on its own makes the generator usable:
//! without one, it refuses to work instead of giving predictable numbers.

use sha2::{Digest, Sha256};

/// How much can be expected from a source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    /// Made for this purpose, such as a hardware generator.
    Strong,
    /// Hard to predict, but maybe not impossible, such as a timer.
    Weak,
}

/// Least number of bytes from strong sources.
const NEEDED: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotSeeded;

pub struct Generator {
    state: [u8; 32],
    strong_bytes: usize,
}

impl Generator {
    pub const fn new() -> Self {
        Self {
            state: [0; 32],
            strong_bytes: 0,
        }
    }

    /// Mixes bytes in.
    pub fn add(&mut self, bytes: &[u8], strength: Strength) {
        // A broken device tends to repeat one value. That is worth nothing.
        let is_stuck = bytes.windows(2).all(|pair| pair[0] == pair[1]);
        if strength == Strength::Strong && !is_stuck {
            self.strong_bytes = self.strong_bytes.saturating_add(bytes.len());
        }
        self.state = hash(&[b"add", &self.state, bytes]);
    }

    pub fn is_ready(&self) -> bool {
        self.strong_bytes >= NEEDED
    }

    /// Fills a buffer. Afterwards, the state no longer reveals what it gave.
    pub fn fill(&mut self, buffer: &mut [u8]) -> Result<(), NotSeeded> {
        if !self.is_ready() {
            return Err(NotSeeded);
        }
        for (index, part) in buffer.chunks_mut(32).enumerate() {
            let block = hash(&[b"out", &self.state, &(index as u64).to_le_bytes()]);
            part.copy_from_slice(&block[..part.len()]);
        }
        self.state = hash(&[b"next", &self.state]);
        Ok(())
    }
}

impl Default for Generator {
    fn default() -> Self {
        Self::new()
    }
}

/// Hashes parts so that moving bytes from one to the next gives another result.
fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed() -> Vec<u8> {
        (0..64).collect()
    }

    #[test]
    fn refuses_to_work_without_a_strong_source() {
        let mut generator = Generator::new();
        generator.add(&seed(), Strength::Weak);
        generator.add(&seed()[..NEEDED - 1], Strength::Strong);
        let mut buffer = [7; 8];
        assert_eq!(generator.fill(&mut buffer), Err(NotSeeded));
        assert_eq!(buffer, [7; 8]);
        generator.add(&[1, 2], Strength::Strong);
        assert_eq!(generator.fill(&mut buffer), Ok(()));
    }

    #[test]
    fn a_stuck_device_does_not_count() {
        for value in [0x00, 0xff] {
            let mut generator = Generator::new();
            generator.add(&[value; 256], Strength::Strong);
            assert!(!generator.is_ready());
        }
    }

    #[test]
    fn output_never_repeats_and_depends_on_every_source() {
        let output = |extra: &[u8]| {
            let mut generator = Generator::new();
            generator.add(&seed(), Strength::Strong);
            generator.add(extra, Strength::Weak);
            let mut buffers = [[0; 100]; 2];
            for buffer in &mut buffers {
                generator.fill(buffer).unwrap();
            }
            buffers
        };
        let [first, second] = output(b"a");
        assert_ne!(first, second);
        assert_ne!(first[..32], first[32..64], "blocks differ");
        assert_ne!(first, output(b"b")[0]);
        assert_eq!(first, output(b"a")[0]);
    }
}
