//! Text model of the terminal: wrapped output, an editable line and scrolling.
//!
//! This only stores characters and their meaning. Colors and pixels belong to
//! the renderer in `clos-ui`.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// What a piece of text means. The theme decides how it looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Style {
    #[default]
    Text,
    Dim,
    Strong,
    Accent,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    pub character: char,
    pub style: Style,
}

/// Destination for styled text.
pub trait Output {
    fn write(&mut self, style: Style, text: &str);

    fn line(&mut self, style: Style, text: &str) {
        self.write(style, text);
        self.write(Style::Text, "\n");
    }
}

/// Position of the cursor inside the visible part of the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub column: usize,
}

const MAX_LINES: usize = 1000;
const TAB_WIDTH: usize = 4;

pub struct Terminal {
    columns: usize,
    rows: usize,
    /// Finished lines, already wrapped to the width of the terminal.
    lines: VecDeque<Vec<Cell>>,
    /// Output that has not been ended with a newline yet.
    open: Vec<Cell>,
    /// Text being edited, shown right after `open`.
    input: Vec<Cell>,
    /// Cursor position inside `input`, or `None` while no input is accepted.
    cursor: Option<usize>,
    /// How many lines the view is scrolled back.
    scroll: usize,
}

impl Terminal {
    /// Creates an empty terminal. Both dimensions are at least one.
    pub fn new(columns: usize, rows: usize) -> Self {
        Self {
            columns: columns.max(1),
            rows: rows.max(1),
            lines: VecDeque::new(),
            open: Vec::new(),
            input: Vec::new(),
            cursor: None,
            scroll: 0,
        }
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    /// Removes all text, except for the line being edited.
    pub fn clear(&mut self) {
        self.lines.clear();
        self.scroll = 0;
    }

    /// Shows the text being edited with the cursor at character `cursor`.
    pub fn set_input(&mut self, text: &str, cursor: usize) {
        self.input.clear();
        self.input.extend(text.chars().map(|character| Cell {
            character,
            style: Style::Text,
        }));
        self.cursor = Some(cursor.min(self.input.len()));
        self.scroll = 0;
    }

    /// Whether the last line of output is finished.
    pub fn is_at_line_start(&self) -> bool {
        self.open.is_empty()
    }

    /// Turns the edited text into regular output and hides the cursor.
    pub fn commit_input(&mut self) {
        let input = core::mem::take(&mut self.input);
        for cell in input {
            self.put(cell);
        }
        self.cursor = None;
        self.new_line();
    }

    /// Scrolls towards older lines by one page, keeping some context.
    pub fn page_up(&mut self) {
        let hidden = self.total_rows().saturating_sub(self.rows);
        self.scroll = (self.scroll + self.page()).min(hidden);
    }

    /// Scrolls back towards the newest line.
    pub fn page_down(&mut self) {
        self.scroll = self.scroll.saturating_sub(self.page());
    }

    /// Number of lines between the view and the newest line.
    pub fn scrolled_back(&self) -> usize {
        self.scroll
    }

    fn page(&self) -> usize {
        self.rows.saturating_sub(2).max(1)
    }

    fn put(&mut self, cell: Cell) {
        self.open.push(cell);
        if self.open.len() == self.columns {
            self.push_line();
        }
    }

    fn new_line(&mut self) {
        self.push_line();
    }

    fn push_line(&mut self) {
        let line = core::mem::take(&mut self.open);
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
        if self.scroll > 0 {
            // Keep showing the same text while new output arrives.
            let hidden = self.total_rows().saturating_sub(self.rows);
            self.scroll = (self.scroll + 1).min(hidden);
        }
    }

    /// Characters after the last finished line: open output, then the input.
    fn live_length(&self) -> usize {
        self.open.len() + self.input.len()
    }

    fn live_rows(&self) -> usize {
        // A cursor behind the last character needs a cell of its own.
        let needed = match self.cursor {
            Some(cursor) => self.live_length().max(self.open.len() + cursor + 1),
            None => self.live_length(),
        };
        needed.div_ceil(self.columns).max(1)
    }

    fn total_rows(&self) -> usize {
        self.lines.len() + self.live_rows()
    }

    fn first_visible(&self) -> usize {
        self.total_rows().saturating_sub(self.rows + self.scroll)
    }

    /// Calls `f` with the cells of every row on screen, from top to bottom.
    /// Rows without text are included, so there are always `rows` calls.
    pub fn for_each_visible_row(&self, mut f: impl FnMut(usize, &mut dyn Iterator<Item = Cell>)) {
        let first = self.first_visible();
        for row in 0..self.rows {
            let line = first + row;
            if let Some(cells) = self.lines.get(line) {
                f(row, &mut cells.iter().copied());
            } else {
                let skip = (line - self.lines.len()) * self.columns;
                let live = self.open.iter().chain(&self.input).copied();
                f(row, &mut live.skip(skip).take(self.columns));
            }
        }
    }

    /// Where to draw the cursor, if it is visible.
    pub fn cursor(&self) -> Option<Cursor> {
        let offset = self.open.len() + self.cursor?;
        let line = self.lines.len() + offset / self.columns;
        let row = line.checked_sub(self.first_visible())?;
        (row < self.rows).then_some(Cursor {
            row,
            column: offset % self.columns,
        })
    }
}

impl Output for Terminal {
    fn write(&mut self, style: Style, text: &str) {
        for character in text.chars() {
            match character {
                '\n' => self.new_line(),
                '\t' => {
                    let spaces = TAB_WIDTH - self.open.len() % TAB_WIDTH;
                    for _ in 0..spaces {
                        self.put(Cell {
                            character: ' ',
                            style,
                        });
                    }
                }
                character if character.is_control() => {}
                character => self.put(Cell { character, style }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(terminal: &Terminal) -> Vec<String> {
        let mut rows = Vec::new();
        terminal.for_each_visible_row(|_, cells| {
            rows.push(cells.map(|cell| cell.character).collect());
        });
        rows
    }

    #[test]
    fn output_is_wrapped_and_scrolls() {
        let mut terminal = Terminal::new(5, 3);
        terminal.write(Style::Text, "one\nlonger line\nend");
        assert_eq!(screen(&terminal), ["r lin", "e", "end"]);
        terminal.page_up();
        assert_eq!(screen(&terminal), ["longe", "r lin", "e"]);
        terminal.page_up();
        assert_eq!(screen(&terminal), ["one", "longe", "r lin"]);
        terminal.page_up();
        assert_eq!(terminal.scrolled_back(), 2);
        for _ in 0..5 {
            terminal.page_down();
        }
        assert_eq!(terminal.scrolled_back(), 0);
    }

    #[test]
    fn view_stays_put_while_scrolled_back() {
        let mut terminal = Terminal::new(10, 2);
        terminal.write(Style::Text, "a\nb\nc\nd\n");
        terminal.page_up();
        let before = screen(&terminal);
        terminal.write(Style::Text, "e\nf\n");
        assert_eq!(screen(&terminal), before);
    }

    #[test]
    fn input_follows_the_prompt_and_wraps() {
        let mut terminal = Terminal::new(6, 3);
        terminal.write(Style::Accent, "> ");
        terminal.set_input("ls", 2);
        assert_eq!(screen(&terminal), ["> ls", "", ""]);
        assert_eq!(terminal.cursor(), Some(Cursor { row: 0, column: 4 }));
        terminal.set_input("help", 4);
        assert_eq!(terminal.cursor(), Some(Cursor { row: 1, column: 0 }));
        terminal.set_input("a longer command", 0);
        assert_eq!(terminal.cursor(), Some(Cursor { row: 0, column: 2 }));
    }

    #[test]
    fn cursor_is_always_visible_while_typing_at_the_bottom() {
        let mut terminal = Terminal::new(4, 2);
        terminal.write(Style::Text, "1\n2\n3\n> ");
        for length in 0..5 {
            terminal.set_input(&"x".repeat(length), length);
            assert!(terminal.cursor().is_some(), "length {length}");
        }
    }

    #[test]
    fn committing_input_ends_the_line() {
        let mut terminal = Terminal::new(20, 3);
        terminal.write(Style::Accent, "> ");
        terminal.set_input("ls", 1);
        terminal.commit_input();
        assert_eq!(terminal.cursor(), None);
        terminal.write(Style::Text, "file");
        assert_eq!(screen(&terminal), ["> ls", "file", ""]);
    }

    #[test]
    fn history_is_bounded() {
        let mut terminal = Terminal::new(10, 2);
        for _ in 0..MAX_LINES * 2 {
            terminal.write(Style::Text, "x\n");
        }
        assert_eq!(terminal.lines.len(), MAX_LINES);
    }

    #[test]
    fn control_characters_are_not_printed() {
        let mut terminal = Terminal::new(20, 1);
        terminal.write(Style::Text, "a\u{1b}[31mb\u{7}\tc");
        assert_eq!(screen(&terminal), ["a[31mb  c"]);
    }
}
