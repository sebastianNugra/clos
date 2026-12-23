//! System tick, driven by channel 0 of the programmable interval timer.

use core::sync::atomic::{AtomicU64, Ordering};

use x86_64::instructions::port::Port;

const PIT_FREQUENCY_HZ: u64 = 1_193_182;
/// About 250 interrupts per second.
const DIVISOR: u16 = 4773;

static TICKS: AtomicU64 = AtomicU64::new(0);

/// Starts the periodic timer.
///
/// # Safety
///
/// Must run once with interrupts disabled.
pub unsafe fn init() {
    const CHANNEL0_RATE_GENERATOR: u8 = 0b0011_0100;
    let [low, high] = DIVISOR.to_le_bytes();
    let mut command = Port::<u8>::new(0x43);
    let mut channel0 = Port::<u8>::new(0x40);
    // SAFETY: standard PIT programming sequence.
    unsafe {
        command.write(CHANNEL0_RATE_GENERATOR);
        channel0.write(low);
        channel0.write(high);
    }
}

pub fn on_tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Milliseconds since the timer interrupt was enabled.
pub fn uptime_ms() -> u64 {
    (u128::from(ticks()) * u128::from(DIVISOR) * 1000 / u128::from(PIT_FREQUENCY_HZ)) as u64
}

/// Sleeps for at least `ms` milliseconds. Interrupts must be enabled.
pub fn sleep_ms(ms: u64) {
    let deadline = uptime_ms() + ms;
    while uptime_ms() < deadline {
        super::wait_for_interrupt(|| uptime_ms() >= deadline);
    }
}
