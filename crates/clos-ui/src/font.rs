//! Text rendering with glyphs rasterised at build time.

use crate::canvas::Canvas;
use crate::color::Color;

/// One rasterised character.
pub struct Glyph {
    character: char,
    offset: u32,
    width: u8,
    height: u8,
    left: i8,
    top: i8,
    /// Horizontal advance in 1/64 pixel.
    advance: u16,
}

/// A typeface at a fixed size.
pub struct Font {
    /// Distance from the top of a line to its baseline.
    pub ascent: i32,
    pub line_height: i32,
    /// Sorted by character.
    glyphs: &'static [Glyph],
}

include!(concat!(env!("OUT_DIR"), "/fonts.rs"));

impl Font {
    fn glyph(&self, character: char) -> Option<&Glyph> {
        let find = |wanted: char| {
            self.glyphs
                .binary_search_by_key(&wanted, |glyph| glyph.character)
                .ok()
                .map(|index| &self.glyphs[index])
        };
        find(character).or_else(|| find('?'))
    }

    /// Width of `text` in pixels.
    pub fn measure(&self, text: &str) -> i32 {
        let advance: i32 = text
            .chars()
            .filter_map(|character| self.glyph(character))
            .map(|glyph| i32::from(glyph.advance))
            .sum();
        (advance + 32) >> 6
    }

    /// Width of one character cell. Only meaningful for monospaced fonts.
    pub fn cell_width(&self) -> i32 {
        self.measure("0")
    }

    /// Draws `text` with the top left corner of its line at `(x, y)` and
    /// returns the horizontal position after it.
    pub fn draw(&self, canvas: &mut Canvas, x: i32, y: i32, text: &str, color: Color) -> i32 {
        self.draw_alpha(canvas, x, y, text, color, 255)
    }

    /// Like [`draw`](Self::draw), with an opacity for the whole text.
    pub fn draw_alpha(
        &self,
        canvas: &mut Canvas,
        x: i32,
        y: i32,
        text: &str,
        color: Color,
        alpha: u8,
    ) -> i32 {
        let mut pen = x * 64;
        for character in text.chars() {
            if let Some(glyph) = self.glyph(character) {
                self.draw_glyph(canvas, glyph, (pen + 32) >> 6, y, color, alpha);
                pen += i32::from(glyph.advance);
            }
        }
        (pen + 32) >> 6
    }

    /// Draws one character at an exact position, for character grids.
    pub fn draw_character(
        &self,
        canvas: &mut Canvas,
        x: i32,
        y: i32,
        character: char,
        color: Color,
    ) {
        if let Some(glyph) = self.glyph(character) {
            self.draw_glyph(canvas, glyph, x, y, color, 255);
        }
    }

    /// Draws `text` ending at `right`.
    pub fn draw_right(&self, canvas: &mut Canvas, right: i32, y: i32, text: &str, color: Color) {
        self.draw(canvas, right - self.measure(text), y, text, color);
    }

    /// Longest beginning of `text` that fits into `width` pixels.
    pub fn fit<'t>(&self, text: &'t str, width: i32) -> &'t str {
        let mut advance = 0;
        for (index, character) in text.char_indices() {
            advance += self
                .glyph(character)
                .map_or(0, |glyph| i32::from(glyph.advance));
            if advance > width * 64 {
                return text[..index].trim_end();
            }
        }
        text
    }

    fn draw_glyph(
        &self,
        canvas: &mut Canvas,
        glyph: &Glyph,
        x: i32,
        y: i32,
        color: Color,
        alpha: u8,
    ) {
        let (width, height) = (usize::from(glyph.width), usize::from(glyph.height));
        if width == 0 || height == 0 {
            return;
        }
        let start = glyph.offset as usize;
        canvas.blend_mask(
            x + i32::from(glyph.left),
            y + self.ascent - i32::from(glyph.top),
            &COVERAGE[start..start + width * height],
            width,
            color,
            alpha,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_font_covers_ascii_and_spanish() {
        for font in [&UI, &UI_SMALL, &UI_STRONG, &TITLE, &MONO] {
            for character in (' '..='~').chain("áéíóúüñÁÉÍÓÚÜÑ¿¡".chars()) {
                assert!(
                    font.glyphs.iter().any(|glyph| glyph.character == character),
                    "missing {character:?}"
                );
            }
        }
    }

    #[test]
    fn mono_font_really_is_monospaced() {
        let advance = MONO.glyph('0').unwrap().advance;
        for character in ' '..='~' {
            assert_eq!(MONO.glyph(character).unwrap().advance, advance);
        }
    }

    #[test]
    fn unknown_characters_fall_back_instead_of_vanishing() {
        assert_eq!(UI.measure("漢"), UI.measure("?"));
    }

    #[test]
    fn fit_never_exceeds_the_width() {
        let text = "A rather long line of text";
        for width in 0..200 {
            let fitting = UI.fit(text, width);
            assert!(text.starts_with(fitting));
            assert!(UI.measure(fitting) <= width);
        }
        assert_eq!(UI.fit(text, 1000), text);
    }

    #[test]
    fn drawing_stays_inside_the_canvas() {
        let mut pixels = vec![0; 40 * 20];
        let mut canvas = Canvas::new(&mut pixels, 40, 20, 40);
        for (x, y) in [(-20, -10), (30, 15), (1000, 1000), (-1000, 5)] {
            TITLE.draw(&mut canvas, x, y, "Wgjñ", 0xffffff);
        }
    }
}
