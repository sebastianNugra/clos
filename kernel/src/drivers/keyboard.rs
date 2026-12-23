//! PS/2 keyboard behind the i8042 controller.
//!
//! The interrupt handler only stores raw scancodes. Decoding happens in the
//! main loop, through [`Keyboard::next_key`].

use clos_core::input::Key;
use clos_core::queue::ByteQueue;
use pc_keyboard::layouts::Us104Key;
use pc_keyboard::{DecodedKey, HandleControl, KeyCode, PS2Keyboard, ScancodeSet1};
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

/// Turns scancodes into key presses, keeping track of the modifier keys.
pub struct Keyboard {
    decoder: PS2Keyboard<Us104Key, ScancodeSet1>,
}

impl Keyboard {
    pub const fn new() -> Self {
        Self {
            decoder: PS2Keyboard::new(
                ScancodeSet1::new(),
                Us104Key,
                HandleControl::MapLettersToUnicode,
            ),
        }
    }

    /// Next key press, or `None` once the queue is empty.
    pub fn next_key(&mut self) -> Option<Key> {
        while let Some(byte) = SCANCODES.pop() {
            // Unknown scancodes are not an error worth reporting: keyboards
            // have plenty of keys that CLOS does not use.
            let Ok(Some(event)) = self.decoder.add_byte(byte) else {
                continue;
            };
            if let Some(key) = self.decoder.process_keyevent(event).and_then(translate) {
                return Some(key);
            }
        }
        None
    }
}

fn translate(key: DecodedKey) -> Option<Key> {
    Some(match key {
        DecodedKey::Unicode('\n' | '\r') => Key::Enter,
        DecodedKey::Unicode('\u{8}') => Key::Backspace,
        DecodedKey::Unicode('\u{7f}') => Key::Delete,
        DecodedKey::Unicode('\t') => Key::Tab,
        DecodedKey::Unicode('\u{1b}') => Key::Escape,
        DecodedKey::Unicode(control @ '\u{1}'..='\u{1a}') => {
            Key::Control(char::from(control as u8 - 1 + b'a'))
        }
        DecodedKey::Unicode(character) if !character.is_control() => Key::Character(character),
        DecodedKey::Unicode(_) => return None,
        DecodedKey::RawKey(code) => match code {
            KeyCode::ArrowLeft => Key::Left,
            KeyCode::ArrowRight => Key::Right,
            KeyCode::ArrowUp => Key::Up,
            KeyCode::ArrowDown => Key::Down,
            KeyCode::Home => Key::Home,
            KeyCode::End => Key::End,
            KeyCode::PageUp => Key::PageUp,
            KeyCode::PageDown => Key::PageDown,
            KeyCode::Delete => Key::Delete,
            _ => return None,
        },
    })
}
