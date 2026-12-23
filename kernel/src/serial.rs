//! Kernel log on the first serial port (COM1, 115200 8N1).
//!
//! Output only: CLOS never accepts commands over the serial line.

use core::fmt::{self, Write};

use spin::Mutex;
use uart_16550::backend::PioBackend;
use uart_16550::{Config, Uart16550};

use crate::arch;

const COM1: u16 = 0x3f8;
/// Polls before giving up on a transmitter that never drains.
const SEND_ATTEMPTS: u32 = 100_000;

static SERIAL: Mutex<Option<Port>> = Mutex::new(None);

struct Port(Uart16550<PioBackend>);

impl Port {
    fn open() -> Option<Self> {
        // SAFETY: COM1 is the standard address of the first serial port, and
        // the `SERIAL` lock (or the panic path, which runs alone) is its only user.
        let mut uart = unsafe { Uart16550::new_port(COM1) }.ok()?;
        uart.init(Config::default()).ok()?;
        Some(Self(uart))
    }

    fn send(&mut self, mut bytes: &[u8]) {
        let mut attempts = 0;
        while !bytes.is_empty() {
            let sent = self.0.send_bytes(bytes);
            bytes = &bytes[sent..];
            if sent > 0 {
                attempts = 0;
            } else {
                attempts += 1;
                if attempts > SEND_ATTEMPTS {
                    return;
                }
                core::hint::spin_loop();
            }
        }
    }
}

impl Write for Port {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                self.send(b"\r\n");
            }
            self.send(line.as_bytes());
        }
        Ok(())
    }
}

/// Opens the port. Returns whether a serial device answered.
pub fn init() -> bool {
    let port = Port::open();
    let present = port.is_some();
    *SERIAL.lock() = port;
    present
}

/// Writes to the log. Does nothing on machines without a serial port.
pub fn write(args: fmt::Arguments) {
    arch::without_interrupts(|| {
        if let Some(port) = SERIAL.lock().as_mut() {
            let _ = port.write_fmt(args);
        }
    });
}

/// Like [`write`], but takes the port over even if the code that crashed was
/// holding its lock.
///
/// # Safety
///
/// Only for the panic path: interrupts disabled and no return to normal code.
pub unsafe fn write_emergency(args: fmt::Arguments) {
    // SAFETY: per this function's contract nothing else runs any more, so
    // releasing a lock left behind by the interrupted code cannot race.
    unsafe { SERIAL.force_unlock() };
    write(args);
}

/// Logs one line with a subsystem tag and the time since boot.
#[macro_export]
macro_rules! log {
    ($tag:literal, $($arg:tt)*) => {{
        let ms = $crate::arch::timer::uptime_ms();
        $crate::serial::write(format_args!(
            "[{:>4}.{:03}] {:<8} {}\n",
            ms / 1000,
            ms % 1000,
            $tag,
            format_args!($($arg)*)
        ));
    }};
}
