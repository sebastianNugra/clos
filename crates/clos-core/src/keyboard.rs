//! Turns PS/2 scancodes into key presses: layouts, modifiers and dead keys.

use pc_keyboard::layouts::Us104Key;
use pc_keyboard::{
    DecodedKey, EventDecoder, HandleControl, KeyCode, KeyboardLayout, Modifiers, PhysicalKeyboard,
    ScancodeSet, ScancodeSet1,
};

use crate::input::Key;

/// What is printed on the keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Us,
    LatinAmerican,
}

impl Layout {
    pub const ALL: [Layout; 2] = [Layout::Us, Layout::LatinAmerican];

    /// Short name for commands and boot options.
    pub const fn name(self) -> &'static str {
        match self {
            Layout::Us => "us",
            Layout::LatinAmerican => "latam",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Layout::Us => "US",
            Layout::LatinAmerican => "Latin American",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layout| layout.name() == name)
    }
}

// Dead keys travel through the layout as combining characters, which no key
// produces otherwise.
const ACUTE: char = '\u{301}';
const DIAERESIS: char = '\u{308}';
const CIRCUMFLEX: char = '\u{302}';
const GRAVE: char = '\u{300}';

/// The accent on its own, or `None` if `character` is not a dead key.
const fn standalone(character: char) -> Option<char> {
    Some(match character {
        ACUTE => '´',
        DIAERESIS => '¨',
        CIRCUMFLEX => '^',
        GRAVE => '`',
        _ => return None,
    })
}

/// The letter with the accent of a dead key, if there is one.
fn compose(accent: char, letter: char) -> Option<char> {
    const PLAIN: &str = "aeiouAEIOU";
    let accented = match accent {
        ACUTE => "áéíóúÁÉÍÓÚ",
        DIAERESIS => "äëïöüÄËÏÖÜ",
        CIRCUMFLEX => "âêîôûÂÊÎÔÛ",
        GRAVE => "àèìòùÀÈÌÒÙ",
        _ => return None,
    };
    let index = PLAIN.chars().position(|plain| plain == letter)?;
    accented.chars().nth(index)
}

/// Characters of the Latin American layout that differ from the US one: alone,
/// with Shift and with AltGr.
const fn latin_american(key: KeyCode) -> Option<(char, char, Option<char>)> {
    Some(match key {
        KeyCode::Oem8 => ('|', '°', Some('¬')),
        KeyCode::Key1 => ('1', '!', None),
        KeyCode::Key2 => ('2', '"', None),
        KeyCode::Key3 => ('3', '#', None),
        KeyCode::Key4 => ('4', '$', None),
        KeyCode::Key5 => ('5', '%', None),
        KeyCode::Key6 => ('6', '&', None),
        KeyCode::Key7 => ('7', '/', None),
        KeyCode::Key8 => ('8', '(', None),
        KeyCode::Key9 => ('9', ')', None),
        KeyCode::Key0 => ('0', '=', None),
        KeyCode::OemMinus => ('\'', '?', Some('\\')),
        KeyCode::OemPlus => ('¿', '¡', None),
        KeyCode::Oem4 => (ACUTE, DIAERESIS, None),
        KeyCode::Oem6 => ('+', '*', Some('~')),
        KeyCode::Oem3 => ('{', '[', Some(CIRCUMFLEX)),
        KeyCode::Oem7 => ('}', ']', Some(GRAVE)),
        KeyCode::Oem5 => ('<', '>', None),
        KeyCode::OemComma => (',', ';', None),
        KeyCode::OemPeriod => ('.', ':', None),
        KeyCode::Oem2 => ('-', '_', None),
        _ => return None,
    })
}

impl KeyboardLayout for Layout {
    fn map_keycode(
        &self,
        key: KeyCode,
        modifiers: &Modifiers,
        handle_ctrl: HandleControl,
    ) -> DecodedKey {
        if *self == Layout::LatinAmerican {
            if key == KeyCode::Oem1 {
                let letter = if modifiers.is_caps() { 'Ñ' } else { 'ñ' };
                return DecodedKey::Unicode(letter);
            }
            if key == KeyCode::Q && modifiers.is_altgr() {
                return DecodedKey::Unicode('@');
            }
            if let Some((alone, shifted, alternate)) = latin_american(key) {
                return DecodedKey::Unicode(match alternate {
                    Some(alternate) if modifiers.is_altgr() => alternate,
                    _ if modifiers.is_shifted() => shifted,
                    _ => alone,
                });
            }
        }
        // Letters, the numeric pad and control keys are the same in both.
        Us104Key.map_keycode(key, modifiers, handle_ctrl)
    }

    fn get_physical(&self) -> PhysicalKeyboard {
        match self {
            Layout::Us => PhysicalKeyboard::Ansi,
            Layout::LatinAmerican => PhysicalKeyboard::Iso,
        }
    }
}

/// Decodes a stream of set 1 scancodes.
pub struct Decoder {
    scancodes: ScancodeSet1,
    events: EventDecoder<Layout>,
    /// Dead key that waits for the letter it belongs to.
    accent: Option<char>,
    /// Second key when one press produces two characters.
    queued: Option<Key>,
}

impl Decoder {
    pub const fn new(layout: Layout) -> Self {
        Self {
            scancodes: ScancodeSet1::new(),
            events: EventDecoder::new(layout, HandleControl::MapLettersToUnicode),
            accent: None,
            queued: None,
        }
    }

    /// Changes the layout and keeps the state of the modifier keys.
    pub fn set_layout(&mut self, layout: Layout) {
        self.events.change_layout(layout);
        self.accent = None;
    }

    /// Consumes scancodes until they complete a key press. Returns `None` once
    /// they run out.
    pub fn next_key(&mut self, scancodes: impl IntoIterator<Item = u8>) -> Option<Key> {
        if let Some(key) = self.queued.take() {
            return Some(key);
        }
        scancodes.into_iter().find_map(|scancode| {
            // Unknown scancodes are not an error worth reporting: keyboards
            // have plenty of keys that CLOS does not use.
            let event = self.scancodes.advance_state(scancode).ok()??;
            let key = translate(self.events.process_keyevent(event)?)?;
            self.apply_accent(key)
        })
    }

    fn apply_accent(&mut self, key: Key) -> Option<Key> {
        let pending = self.accent.take();
        let Key::Character(character) = key else {
            // Backspace takes back the accent itself, not the letter before.
            let undone = pending.is_some() && key == Key::Backspace;
            return (!undone).then_some(key);
        };
        let Some(accent) = pending else {
            if standalone(character).is_some() {
                self.accent = Some(character);
                return None;
            }
            return Some(key);
        };
        if let Some(letter) = compose(accent, character) {
            return Some(Key::Character(letter));
        }
        // No such letter: the accent is typed on its own. A space only ends it.
        if character != ' ' && character != accent {
            let character = standalone(character).unwrap_or(character);
            self.queued = Some(Key::Character(character));
        }
        standalone(accent).map(Key::Character)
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

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: u8 = 0x2a;
    const CONTROL: u8 = 0x1d;
    const CAPS: u8 = 0x3a;
    const A: u8 = 0x1e;
    const U: u8 = 0x16;
    const T: u8 = 0x14;
    const Q: u8 = 0x10;
    const SPACE: u8 = 0x39;
    const BACKSPACE: u8 = 0x0e;
    /// The key to the right of P: acute alone, diaeresis with Shift.
    const ACCENT: u8 = 0x1a;

    fn press(key: u8) -> Vec<u8> {
        vec![key, key | 0x80]
    }

    fn with(modifier: &[u8], key: u8) -> Vec<u8> {
        let mut release = modifier.to_vec();
        *release.last_mut().unwrap() |= 0x80;
        [modifier.to_vec(), press(key), release].concat()
    }

    fn shift(key: u8) -> Vec<u8> {
        with(&[SHIFT], key)
    }

    fn alt_gr(key: u8) -> Vec<u8> {
        with(&[0xe0, 0x38], key)
    }

    fn keys(decoder: &mut Decoder, scancodes: &[Vec<u8>]) -> Vec<Key> {
        let mut scancodes = scancodes.concat().into_iter();
        std::iter::from_fn(|| decoder.next_key(scancodes.by_ref())).collect()
    }

    fn typed(layout: Layout, scancodes: &[Vec<u8>]) -> String {
        keys(&mut Decoder::new(layout), scancodes)
            .into_iter()
            .map(|key| match key {
                Key::Character(character) => character,
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    }

    fn latam(scancodes: &[Vec<u8>]) -> String {
        typed(Layout::LatinAmerican, scancodes)
    }

    /// Scancodes of the keys that are not letters, row by row.
    const SYMBOLS: [u8; 21] = [
        0x29, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0x0c, 0x0d, 0x1b, 0x27, 0x28, 0x2b, 0x56, 0x33, 0x34,
        0x35,
    ];

    #[test]
    fn latin_american_symbols() {
        assert_eq!(latam(&SYMBOLS.map(press)), "|1234567890'¿+ñ{}<,.-");
        assert_eq!(latam(&SYMBOLS.map(shift)), "°!\"#$%&/()=?¡*Ñ[]>;:_");
        let alternate = [0x29, 0x0c, 0x1b, Q].map(alt_gr);
        assert_eq!(latam(&alternate), "¬\\~@");
    }

    #[test]
    fn us_symbols_are_unchanged() {
        let without_iso_key: Vec<u8> = SYMBOLS.into_iter().filter(|&key| key != 0x56).collect();
        let all = |f: fn(u8) -> Vec<u8>| {
            without_iso_key
                .iter()
                .map(|&key| f(key))
                .collect::<Vec<_>>()
        };
        assert_eq!(typed(Layout::Us, &all(press)), "`1234567890-=];'\\,./");
        assert_eq!(typed(Layout::Us, &all(shift)), "~!@#$%^&*()_+}:\"|<>?");
        assert_eq!(typed(Layout::Us, &[press(ACCENT), press(A)]), "[a");
    }

    #[test]
    fn dead_keys_add_accents() {
        assert_eq!(latam(&[press(ACCENT), press(A)]), "á");
        assert_eq!(latam(&[press(ACCENT), shift(A)]), "Á");
        assert_eq!(latam(&[shift(ACCENT), press(U)]), "ü");
        assert_eq!(
            latam(&[alt_gr(0x28), press(A), alt_gr(0x2b), press(A)]),
            "âà"
        );
    }

    #[test]
    fn dead_keys_without_a_letter() {
        assert_eq!(latam(&[press(ACCENT), press(SPACE)]), "´");
        assert_eq!(latam(&[press(ACCENT), press(ACCENT)]), "´");
        assert_eq!(latam(&[press(ACCENT), press(T), press(A)]), "´ta");
        assert_eq!(latam(&[press(ACCENT), shift(ACCENT), press(A)]), "´¨a");
        // The accent can be taken back without losing what was typed before.
        let undone = [press(T), press(ACCENT), press(BACKSPACE), press(A)];
        assert_eq!(latam(&undone), "ta");
    }

    #[test]
    fn caps_lock_affects_letters_only() {
        let scancodes = [press(CAPS), press(0x27), press(A), press(3), shift(0x27)];
        assert_eq!(latam(&scancodes), "ÑA2ñ");
    }

    #[test]
    fn control_keys_work_in_every_layout() {
        for layout in Layout::ALL {
            let mut decoder = Decoder::new(layout);
            let scancodes = [with(&[CONTROL], 0x2e), press(0x1c), vec![0xe0, 0x48]];
            let expected = [Key::Control('c'), Key::Enter, Key::Up];
            assert_eq!(keys(&mut decoder, &scancodes), expected, "{layout:?}");
        }
    }

    #[test]
    fn changing_the_layout_keeps_caps_lock_and_drops_the_accent() {
        let mut decoder = Decoder::new(Layout::LatinAmerican);
        assert_eq!(keys(&mut decoder, &[press(CAPS), press(ACCENT)]), []);
        decoder.set_layout(Layout::Us);
        let after = keys(&mut decoder, &[press(A), press(0x35)]);
        assert_eq!(after, [Key::Character('A'), Key::Character('/')]);
    }

    #[test]
    fn no_scancode_can_break_the_decoder() {
        for layout in Layout::ALL {
            let mut decoder = Decoder::new(layout);
            for first in 0..=255 {
                for second in 0..=255 {
                    keys(&mut decoder, &[vec![0xe0, first, second, 0xe1, second]]);
                }
            }
        }
    }

    #[test]
    fn names_identify_layouts() {
        for layout in Layout::ALL {
            assert_eq!(Layout::from_name(layout.name()), Some(layout));
        }
        assert_eq!(Layout::from_name("klingon"), None);
    }
}
