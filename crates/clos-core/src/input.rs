//! Input events, independent of the device they come from.

/// A key press after the keyboard layout and modifiers have been applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Character(char),
    /// A letter pressed together with Ctrl, in lower case.
    Control(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}
