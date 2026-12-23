//! The kernel's source of random numbers.

use core::arch::x86_64::_rdtsc;

use clos_core::random::{Generator, NotSeeded, Strength};
use spin::Mutex;

use crate::arch::{self, cpu, timer};
use crate::drivers::virtio;

static GENERATOR: Mutex<Generator> = Mutex::new(Generator::new());

/// Collects randomness from everything there is. Returns the names of the
/// sources that are good enough for cryptography.
pub fn init() -> &'static str {
    let mut from_device = [0; 64];
    let device = virtio::read_random(&mut from_device);
    let mut from_cpu = [0; 64];
    let processor = cpu::read_random(&mut from_cpu);
    let mut generator = GENERATOR.lock();
    if device {
        generator.add(&from_device, Strength::Strong);
    }
    if processor {
        generator.add(&from_cpu, Strength::Strong);
    }
    generator.add(&time_stamp(), Strength::Weak);
    match (device, processor) {
        (true, true) => "virtio and CPU",
        (true, false) => "virtio",
        (false, true) => "CPU",
        (false, false) => "none",
    }
}

fn time_stamp() -> [u8; 16] {
    // SAFETY: every x86_64 CPU has this counter, and CLOS does not restrict it.
    let cycles = unsafe { _rdtsc() };
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&cycles.to_le_bytes());
    bytes[8..].copy_from_slice(&timer::ticks().to_le_bytes());
    bytes
}

pub fn fill(buffer: &mut [u8]) -> Result<(), NotSeeded> {
    arch::without_interrupts(|| {
        let mut generator = GENERATOR.lock();
        generator.add(&time_stamp(), Strength::Weak);
        generator.fill(buffer)
    })
}
