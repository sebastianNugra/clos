//! Editing of the command line, with history.

use alloc::string::String;
use alloc::vec::Vec;

use crate::input::Key;

const DEFAULT_LIMIT: usize = 256;
const MAX_HISTORY: usize = 50;

/// Result of a key press.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineEvent {
    /// The key means nothing to the editor.
    Ignored,
    /// The text or the cursor may have changed.
    Edited,
    /// Enter was pressed. The editor is empty again.
    Submitted(String),
    /// Ctrl+C was pressed. The editor is empty again.
    Cancelled,
}

pub struct LineEditor {
    /// Most characters in a line.
    limit: usize,
    text: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    /// Position in the history while browsing it, and the text typed before.
    browsing: Option<(usize, Vec<char>)>,
}

impl LineEditor {
    pub fn new() -> Self {
        Self::with_limit(DEFAULT_LIMIT)
    }

    pub fn with_limit(limit: usize) -> Self {
        Self {
            limit,
            text: Vec::new(),
            cursor: 0,
            history: Vec::new(),
            browsing: None,
        }
    }

    /// Discards the text without adding it to the history.
    pub fn clear(&mut self) {
        self.reset();
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// Cursor position in characters.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_cursor_at_end(&self) -> bool {
        self.cursor == self.text.len()
    }

    /// Replaces the text and moves the cursor to its end.
    pub fn set_text(&mut self, text: &str) {
        self.text = text.chars().take(self.limit).collect();
        self.cursor = self.text.len();
    }

    pub fn handle(&mut self, key: Key) -> LineEvent {
        match key {
            Key::Character(character) => {
                if self.text.len() < self.limit {
                    self.text.insert(self.cursor, character);
                    self.cursor += 1;
                }
            }
            Key::Enter => {
                let line = self.text();
                self.reset();
                let is_new = self.history.last().is_none_or(|last| *last != line);
                if is_new && !line.trim().is_empty() {
                    if self.history.len() == MAX_HISTORY {
                        self.history.remove(0);
                    }
                    self.history.push(line.clone());
                }
                return LineEvent::Submitted(line);
            }
            Key::Control('c') => {
                self.reset();
                return LineEvent::Cancelled;
            }
            Key::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.text.remove(self.cursor);
                }
            }
            Key::Delete => {
                if self.cursor < self.text.len() {
                    self.text.remove(self.cursor);
                }
            }
            Key::Left => self.cursor = self.cursor.saturating_sub(1),
            Key::Right => self.cursor = (self.cursor + 1).min(self.text.len()),
            Key::Home | Key::Control('a') => self.cursor = 0,
            Key::End | Key::Control('e') => self.cursor = self.text.len(),
            Key::Control('u') => {
                self.text.drain(..self.cursor);
                self.cursor = 0;
            }
            Key::Control('k') => self.text.truncate(self.cursor),
            Key::Up => self.browse_back(),
            Key::Down => self.browse_forward(),
            _ => return LineEvent::Ignored,
        }
        LineEvent::Edited
    }

    fn reset(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.browsing = None;
    }

    fn browse_back(&mut self) {
        let index = match &self.browsing {
            Some((index, _)) => index.checked_sub(1),
            None => self.history.len().checked_sub(1),
        };
        let Some(index) = index else {
            return;
        };
        let draft = match self.browsing.take() {
            Some((_, draft)) => draft,
            None => core::mem::take(&mut self.text),
        };
        self.browsing = Some((index, draft));
        let line = self.history[index].clone();
        self.set_text(&line);
    }

    fn browse_forward(&mut self) {
        let Some((index, draft)) = self.browsing.take() else {
            return;
        };
        if let Some(line) = self.history.get(index + 1).cloned() {
            self.browsing = Some((index + 1, draft));
            self.set_text(&line);
        } else {
            self.text = draft;
            self.cursor = self.text.len();
        }
    }
}

impl Default for LineEditor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(editor: &mut LineEditor, text: &str) {
        for character in text.chars() {
            editor.handle(Key::Character(character));
        }
    }

    fn submit(editor: &mut LineEditor, text: &str) {
        type_text(editor, text);
        assert_eq!(editor.handle(Key::Enter), LineEvent::Submitted(text.into()));
    }

    #[test]
    fn edits_in_the_middle() {
        let mut editor = LineEditor::new();
        type_text(&mut editor, "hllo!");
        editor.handle(Key::Home);
        editor.handle(Key::Right);
        type_text(&mut editor, "e");
        assert_eq!((editor.text().as_str(), editor.cursor()), ("hello!", 2));
        editor.handle(Key::End);
        editor.handle(Key::Backspace);
        editor.handle(Key::Home);
        editor.handle(Key::Delete);
        assert_eq!(editor.text(), "ello");
        editor.handle(Key::Right);
        editor.handle(Key::Control('k'));
        assert_eq!(editor.text(), "e");
        editor.handle(Key::Control('u'));
        assert_eq!(editor.text(), "");
    }

    #[test]
    fn keys_at_the_edges_are_harmless() {
        let mut editor = LineEditor::new();
        for key in [
            Key::Backspace,
            Key::Delete,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
        ] {
            editor.handle(key);
        }
        assert_eq!((editor.text().as_str(), editor.cursor()), ("", 0));
        assert_eq!(editor.handle(Key::Escape), LineEvent::Ignored);
    }

    #[test]
    fn works_with_characters_of_several_bytes() {
        let mut editor = LineEditor::new();
        type_text(&mut editor, "añó");
        editor.handle(Key::Left);
        editor.handle(Key::Backspace);
        assert_eq!((editor.text().as_str(), editor.cursor()), ("aó", 1));
    }

    #[test]
    fn length_is_limited() {
        let mut editor = LineEditor::new();
        type_text(&mut editor, &"x".repeat(1000));
        assert_eq!(editor.text().len(), DEFAULT_LIMIT);
    }

    #[test]
    fn history_keeps_the_draft() {
        let mut editor = LineEditor::new();
        submit(&mut editor, "first");
        submit(&mut editor, "second");
        submit(&mut editor, "second");
        submit(&mut editor, " ");
        type_text(&mut editor, "draft");
        let mut seen = Vec::new();
        for key in [Key::Up, Key::Up, Key::Up, Key::Down, Key::Down, Key::Down] {
            editor.handle(key);
            seen.push(editor.text());
        }
        assert_eq!(
            seen,
            ["second", "first", "first", "second", "draft", "draft"]
        );
    }

    #[test]
    fn cancelling_discards_the_text() {
        let mut editor = LineEditor::new();
        type_text(&mut editor, "abc");
        assert_eq!(editor.handle(Key::Control('c')), LineEvent::Cancelled);
        assert_eq!(editor.text(), "");
        editor.handle(Key::Up);
        assert_eq!(editor.text(), "");
    }
}
