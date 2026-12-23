//! Breaks text between words while it arrives.

use alloc::string::String;

pub struct Wrapper {
    width: usize,
    column: usize,
    /// The word at the end of the text so far. It may still grow.
    word: String,
    /// Spaces before that word, which are dropped if the line breaks there.
    spaces: usize,
}

impl Wrapper {
    pub fn new(width: usize) -> Self {
        Self {
            width: width.max(1),
            column: 0,
            word: String::new(),
            spaces: 0,
        }
    }

    /// Takes more text and returns what can be shown already.
    pub fn push(&mut self, text: &str) -> String {
        let mut out = String::new();
        for character in text.chars() {
            match character {
                '\n' => {
                    self.end_word(&mut out);
                    out.push('\n');
                    (self.column, self.spaces) = (0, 0);
                }
                ' ' | '\t' => {
                    self.end_word(&mut out);
                    self.spaces += 1;
                }
                '\r' => {}
                character => {
                    self.word.push(character);
                    // A word that fills a line by itself has to be cut anyway.
                    if self.word.chars().count() == self.width {
                        self.end_word(&mut out);
                    }
                }
            }
        }
        out
    }

    /// Returns what is left at the end of the text.
    pub fn finish(&mut self) -> String {
        let mut out = String::new();
        self.end_word(&mut out);
        (self.column, self.spaces) = (0, 0);
        out
    }

    fn end_word(&mut self, out: &mut String) {
        if self.word.is_empty() {
            return;
        }
        let length = self.word.chars().count();
        // The last column stays free: the terminal would start a new line by
        // itself after it, and a line break that follows would leave a gap.
        if self.column > 0 && self.column + self.spaces + length >= self.width {
            out.push('\n');
            self.column = 0;
        } else {
            for _ in 0..self.spaces {
                out.push(' ');
            }
            self.column += self.spaces;
        }
        out.push_str(&self.word);
        self.column += length;
        self.word.clear();
        self.spaces = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(text: &str, width: usize) -> String {
        let run = |size: usize| {
            let mut wrapper = Wrapper::new(width);
            let characters: Vec<char> = text.chars().collect();
            let mut out: String = characters
                .chunks(size)
                .map(|part| wrapper.push(&part.iter().collect::<String>()))
                .collect();
            out.push_str(&wrapper.finish());
            out
        };
        let whole = run(text.chars().count().max(1));
        for size in 1..10 {
            assert_eq!(run(size), whole);
        }
        whole
    }

    #[test]
    fn breaks_between_words() {
        assert_eq!(wrap("one two three four", 10), "one two\nthree\nfour");
        assert_eq!(wrap("a\n\n  indented", 40), "a\n\n  indented");
        assert_eq!(wrap("año señal ñu", 8), "año\nseñal\nñu");
    }

    #[test]
    fn no_line_is_too_long_and_nothing_is_lost() {
        let text =
            "Lorem ipsum dolor sit amet, incomprehensibilities consectetur 12345678901234567890";
        for width in 1..60 {
            let wrapped = wrap(text, width);
            assert!(wrapped.lines().all(|line| line.chars().count() <= width));
            let letters = |text: &str| text.split_whitespace().collect::<String>();
            assert_eq!(letters(&wrapped), letters(text));
        }
    }
}
