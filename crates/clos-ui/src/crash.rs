//! Screen shown when the kernel stops because of an error.
//!
//! Runs in the panic path, so it does not allocate and does not depend on any
//! other state of the interface.

use crate::art;
use crate::canvas::Canvas;
use crate::font::{self, Font};
use crate::theme::ThemeKind;

pub fn draw(canvas: &mut Canvas, title: &str, message: &str, details: &str) {
    let theme = ThemeKind::Dark.theme();
    canvas.fill(canvas.bounds(), theme.base);
    let width = (canvas.width() - 80).min(760);
    let x = (canvas.width() - width) / 2;
    let mut y = (canvas.height() / 2 - 170).max(20);

    art::logo(canvas, (x + 24, y + 24), 24, theme.strong, theme.error, 255);
    y += 76;
    font::TITLE.draw(canvas, x, y, title, theme.strong);
    y += 40;
    y = paragraph(canvas, &font::MONO, (x, y, width), message, theme.error) + 10;
    y = paragraph(canvas, &font::MONO, (x, y, width), details, theme.dim) + 22;
    let advice = "CLOS has stopped. Restart the machine to continue.";
    paragraph(canvas, &font::UI, (x, y, width), advice, theme.text);
}

/// Draws text over as many lines as it needs and returns the position below.
fn paragraph(
    canvas: &mut Canvas,
    font: &Font,
    (x, mut y, width): (i32, i32, i32),
    text: &str,
    color: u32,
) -> i32 {
    let mut rest = text.trim();
    while !rest.is_empty() {
        let mut line = font.fit(rest, width);
        if line.len() < rest.len()
            && !rest[line.len()..].starts_with(' ')
            && let Some(space) = line.rfind(' ')
        {
            line = &line[..space];
        }
        if line.is_empty() {
            break;
        }
        font.draw(canvas, x, y, line, color);
        y += font.line_height;
        rest = rest[line.len()..].trim_start();
    }
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_and_odd_messages_do_not_hang() {
        for (width, height) in [(320, 200), (90, 60), (1280, 800)] {
            let mut pixels = vec![0; width * height];
            let mut canvas = Canvas::new(&mut pixels, width, height, width);
            for message in [
                "",
                " ",
                "short",
                &"word ".repeat(500),
                &"x".repeat(2000),
                "ñ漢字",
            ] {
                draw(&mut canvas, "Kernel panic", message, message);
            }
        }
    }
}
