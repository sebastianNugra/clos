//! Draws the terminal's text, repainting only the rows that changed.

use alloc::vec;
use alloc::vec::Vec;

use clos_core::terminal::{Cell, Cursor, Terminal};

use crate::canvas::{Canvas, Rect};
use crate::font::{Font, MONO};
use crate::theme::Theme;

const FONT: &Font = &MONO;

/// Remembers what is on screen to find out which rows need repainting.
pub struct TerminalView {
    area: Rect,
    /// Fingerprint of each row as it was last painted.
    painted: Vec<Option<u64>>,
}

impl TerminalView {
    /// A view that fills `area` with as many whole character cells as fit.
    pub fn new(area: Rect) -> Self {
        let rows = (area.height / FONT.line_height).max(1) as usize;
        Self {
            area,
            painted: vec![None; rows],
        }
    }

    /// Size in characters, for [`Terminal::new`].
    pub fn size(&self) -> (usize, usize) {
        let columns = (self.area.width / FONT.cell_width()).max(1) as usize;
        (columns, self.painted.len())
    }

    /// Forgets what is on screen, so that the next draw repaints everything.
    pub fn invalidate(&mut self) {
        self.painted.fill(None);
    }

    /// Repaints the changed rows and returns the area they cover.
    pub fn draw(
        &mut self,
        canvas: &mut Canvas,
        theme: &Theme,
        terminal: &Terminal,
        cursor_on: bool,
    ) -> Rect {
        let cursor = terminal.cursor().filter(|_| cursor_on);
        let mut damage = Rect::default();
        terminal.for_each_visible_row(|row, cells| {
            let Some(painted) = self.painted.get_mut(row) else {
                return;
            };
            let cells: Vec<Cell> = cells.collect();
            let cursor = cursor.filter(|cursor| cursor.row == row);
            let fingerprint = fingerprint(&cells, cursor);
            if *painted == Some(fingerprint) {
                return;
            }
            *painted = Some(fingerprint);
            let strip = Rect::new(
                self.area.x,
                self.area.y + row as i32 * FONT.line_height,
                self.area.width,
                FONT.line_height,
            );
            draw_row(canvas, theme, strip, &cells, cursor);
            damage = damage.union(&strip);
        });
        damage
    }
}

fn draw_row(
    canvas: &mut Canvas,
    theme: &Theme,
    strip: Rect,
    cells: &[Cell],
    cursor: Option<Cursor>,
) {
    canvas.fill(strip, theme.panel);
    let position = |column: usize| strip.x + column as i32 * FONT.cell_width();
    if let Some(cursor) = cursor {
        let block = Rect::new(
            position(cursor.column),
            strip.y + 1,
            FONT.cell_width(),
            strip.height - 2,
        );
        canvas.fill(block, theme.accent);
    }
    for (column, cell) in cells.iter().enumerate() {
        if cell.character == ' ' {
            continue;
        }
        let under_cursor = cursor.is_some_and(|cursor| cursor.column == column);
        let color = if under_cursor {
            theme.panel
        } else {
            theme.style(cell.style)
        };
        FONT.draw_character(canvas, position(column), strip.y, cell.character, color);
    }
}

/// FNV-1a over everything that affects how a row looks.
fn fingerprint(cells: &[Cell], cursor: Option<Cursor>) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |value: u64| hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
    add(cursor.map_or(0, |cursor| cursor.column as u64 + 1));
    for cell in cells {
        add(u64::from(cell.character) | (cell.style as u64) << 32);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeKind;
    use clos_core::terminal::{Output, Style};

    #[test]
    fn only_changed_rows_are_repainted() {
        let theme = ThemeKind::Dark.theme();
        let mut pixels = vec![0; 200 * 100];
        let mut canvas = Canvas::new(&mut pixels, 200, 100, 200);
        let mut view = TerminalView::new(Rect::new(0, 0, 200, 100));
        let (columns, rows) = view.size();
        assert_eq!((columns, rows), (22, 5));
        let mut terminal = Terminal::new(columns, rows);

        let all = view.draw(&mut canvas, theme, &terminal, false);
        assert_eq!(all, Rect::new(0, 0, 200, 100));
        assert!(view.draw(&mut canvas, theme, &terminal, false).is_empty());

        terminal.write(Style::Text, "one\ntwo");
        let changed = view.draw(&mut canvas, theme, &terminal, false);
        assert_eq!(changed, Rect::new(0, 0, 200, 2 * FONT.line_height));

        terminal.set_input("", 0);
        let cursor = view.draw(&mut canvas, theme, &terminal, true);
        assert_eq!(
            cursor,
            Rect::new(0, FONT.line_height, 200, FONT.line_height)
        );

        view.invalidate();
        let all = view.draw(&mut canvas, theme, &terminal, true);
        assert_eq!(all, Rect::new(0, 0, 200, 100));
    }
}
