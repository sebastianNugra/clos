//! PS/2 keyboard behind the i8042 controller.
//!
//! The interrupt handler only stores raw scancodes. The main loop decodes them
//! with [`clos_core::keyboard`].

use clos_core::queue::ByteQueue;
use x86_64::instructions::port::Port;

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;
const COMMAND: u16 = 0x64;

const STATUS_OUTPUT_FULL: u8 = 1 << 0;
const STATUS_INPUT_FULL: u8 = 1 << 1;
const STATUS_FROM_MOUSE: u8 = 1 << 5;

const CONFIG_KEYBOARD_INTERRUPT: u8 = 1 << 0;
const CONFIG_MOUSE_INTERRUPT: u8 = 1 << 1;
const CONFIG_KEYBOARD_CLOCK_OFF: u8 = 1 << 4;
const CONFIG_TRANSLATE_TO_SET1: u8 = 1 << 6;

const ACKNOWLEDGE: u8 = 0xfa;
const RESEND: u8 = 0xfe;

static SCANCODES: ByteQueue<256> = ByteQueue::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardError {
    /// Nothing answers at the controller's ports.
    NoController,
    /// The controller works, but no keyboard answers behind it.
    NoKeyboard,
}

fn status() -> u8 {
    // SAFETY: reading the status register has no side effects.
    unsafe { Port::<u8>::new(STATUS).read() }
}

fn read_data() -> u8 {
    // SAFETY: consumes one byte of the controller's output buffer.
    unsafe { Port::<u8>::new(DATA).read() }
}

/// Polls `ready` for a bounded time. Each port read takes about a microsecond.
fn poll(ready: impl Fn(u8) -> bool) -> Result<(), KeyboardError> {
    for _ in 0..50_000 {
        if ready(status()) {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err(KeyboardError::NoController)
}

fn write(port: u16, value: u8) -> Result<(), KeyboardError> {
    poll(|status| status & STATUS_INPUT_FULL == 0)?;
    // SAFETY: the input buffer is empty, and both ports belong to the i8042.
    unsafe { Port::<u8>::new(port).write(value) };
    Ok(())
}

fn read() -> Result<u8, KeyboardError> {
    poll(|status| status & STATUS_OUTPUT_FULL != 0)?;
    Ok(read_data())
}

fn flush() {
    for _ in 0..64 {
        if status() & STATUS_OUTPUT_FULL == 0 {
            break;
        }
        read_data();
    }
}

/// Sends a byte to the keyboard and waits until it accepts it.
fn send_to_keyboard(byte: u8) -> Result<(), KeyboardError> {
    for _ in 0..3 {
        write(DATA, byte)?;
        // Skip key events that were already on their way.
        for _ in 0..16 {
            match read().map_err(|_| KeyboardError::NoKeyboard)? {
                ACKNOWLEDGE => return Ok(()),
                RESEND => break,
                _ => {}
            }
        }
    }
    Err(KeyboardError::NoKeyboard)
}

/// Brings the controller and the keyboard to a known state, whatever the
/// firmware left behind. Must run with interrupts disabled.
pub fn init() -> Result<(), KeyboardError> {
    const DISABLE_MOUSE: u8 = 0xa7;
    const DISABLE_KEYBOARD: u8 = 0xad;
    const ENABLE_KEYBOARD: u8 = 0xae;
    const READ_CONFIG: u8 = 0x20;
    const WRITE_CONFIG: u8 = 0x60;
    const STOP_SCANNING: u8 = 0xf5;
    const SELECT_SCANCODE_SET: u8 = 0xf0;
    const START_SCANNING: u8 = 0xf4;

    // Ports without a device read as all ones.
    if status() == 0xff {
        return Err(KeyboardError::NoController);
    }
    write(COMMAND, DISABLE_KEYBOARD)?;
    write(COMMAND, DISABLE_MOUSE)?;
    flush();
    write(COMMAND, READ_CONFIG)?;
    let config = read()?;
    let quiet = (config | CONFIG_TRANSLATE_TO_SET1)
        & !(CONFIG_KEYBOARD_INTERRUPT | CONFIG_MOUSE_INTERRUPT | CONFIG_KEYBOARD_CLOCK_OFF);
    write(COMMAND, WRITE_CONFIG)?;
    write(DATA, quiet)?;
    write(COMMAND, ENABLE_KEYBOARD)?;

    // The keyboard sends set 2 and the controller translates it to set 1.
    send_to_keyboard(STOP_SCANNING)?;
    send_to_keyboard(SELECT_SCANCODE_SET)?;
    send_to_keyboard(2)?;
    send_to_keyboard(START_SCANNING)?;
    flush();
    write(COMMAND, WRITE_CONFIG)?;
    write(DATA, quiet | CONFIG_KEYBOARD_INTERRUPT)
}

/// Interrupt handler: moves the pending bytes to the queue.
pub fn on_interrupt() {
    for _ in 0..16 {
        let status = status();
        if status & STATUS_OUTPUT_FULL == 0 {
            break;
        }
        let byte = read_data();
        if status & STATUS_FROM_MOUSE == 0 {
            SCANCODES.push(byte);
        }
    }
}

/// Whether there is input waiting to be decoded.
pub fn has_input() -> bool {
    !SCANCODES.is_empty()
}

/// Oldest scancode that has not been decoded yet.
pub fn next_scancode() -> Option<u8> {
    SCANCODES.pop()
}
