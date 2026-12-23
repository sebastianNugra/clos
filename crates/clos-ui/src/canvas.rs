//! Drawing primitives. Everything is clipped, so no position can be invalid.

use crate::color::{Color, blend, scale};

/// An axis-aligned rectangle in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn right(&self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.height
    }

    /// The rectangle without a border of `amount` pixels on every side.
    pub const fn inset(&self, amount: i32) -> Self {
        Self::new(
            self.x + amount,
            self.y + amount,
            self.width - 2 * amount,
            self.height - 2 * amount,
        )
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let width = (self.right().min(other.right()) - x).max(0);
        let height = (self.bottom().min(other.bottom()) - y).max(0);
        Rect::new(x, y, width, height)
    }

    /// Smallest rectangle that contains both. Empty rectangles are ignored.
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }

    pub const fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

/// A drawing surface over a pixel buffer.
pub struct Canvas<'a> {
    pixels: &'a mut [Color],
    width: i32,
    height: i32,
    stride: usize,
}

impl<'a> Canvas<'a> {
    /// Wraps a buffer whose rows are `stride` pixels apart.
    ///
    /// # Panics
    ///
    /// If the buffer is too small for the given size.
    pub fn new(pixels: &'a mut [Color], width: usize, height: usize, stride: usize) -> Self {
        assert!(width <= stride && pixels.len() >= stride * height);
        Self {
            pixels,
            width: width as i32,
            height: height as i32,
            stride,
        }
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    /// Calls `f` for each visible row of `rect`, with the coordinates of the
    /// row's first pixel and its pixels.
    pub fn rows(&mut self, rect: Rect, mut f: impl FnMut(i32, i32, &mut [Color])) {
        let visible = rect.intersect(&self.bounds());
        if visible.is_empty() {
            return;
        }
        for y in visible.y..visible.bottom() {
            let start = y as usize * self.stride + visible.x as usize;
            f(
                visible.x,
                y,
                &mut self.pixels[start..start + visible.width as usize],
            );
        }
    }

    pub fn fill(&mut self, rect: Rect, color: Color) {
        self.rows(rect, |_, _, row| row.fill(color));
    }

    pub fn fill_alpha(&mut self, rect: Rect, color: Color, alpha: u8) {
        self.rows(rect, |_, _, row| {
            for pixel in row {
                *pixel = blend(*pixel, color, alpha);
            }
        });
    }

    /// Blends `color` through a coverage mask whose rows are `width` wide.
    pub fn blend_mask(
        &mut self,
        x: i32,
        y: i32,
        mask: &[u8],
        width: usize,
        color: Color,
        alpha: u8,
    ) {
        let height = mask.len() / width.max(1);
        let rect = Rect::new(x, y, width as i32, height as i32);
        self.rows(rect, |row_x, row_y, row| {
            let start = (row_y - y) as usize * width + (row_x - x) as usize;
            for (pixel, &coverage) in row.iter_mut().zip(&mask[start..]) {
                match scale(coverage, alpha) {
                    0 => {}
                    alpha => *pixel = blend(*pixel, color, alpha),
                }
            }
        });
    }

    /// Fills any shape with smooth edges. `inside` receives coordinates in
    /// 1/8 pixel and is sampled 16 times per pixel.
    pub fn fill_shape(
        &mut self,
        bounds: Rect,
        color: Color,
        alpha: u8,
        inside: impl Fn(i32, i32) -> bool,
    ) {
        self.rows(bounds, |row_x, y, row| {
            for (x, pixel) in (row_x..).zip(row) {
                let hits = (0..16)
                    .filter(|sample| {
                        inside(x * 8 + (sample % 4) * 2 + 1, y * 8 + (sample / 4) * 2 + 1)
                    })
                    .count() as u32;
                if hits > 0 {
                    let coverage = (hits * 255 / 16) as u8;
                    *pixel = blend(*pixel, color, scale(coverage, alpha));
                }
            }
        });
    }

    /// Fills a rectangle with rounded corners.
    pub fn fill_rounded(&mut self, rect: Rect, radius: i32, color: Color, alpha: u8) {
        let radius = radius.min(rect.width / 2).min(rect.height / 2).max(0);
        let middle = Rect::new(
            rect.x,
            rect.y + radius,
            rect.width,
            rect.height - 2 * radius,
        );
        self.fill_alpha(middle, color, alpha);
        for (y, center_y) in [
            (rect.y, rect.y + radius),
            (rect.bottom() - radius, rect.bottom() - radius),
        ] {
            let edge = Rect::new(rect.x + radius, y, rect.width - 2 * radius, radius);
            self.fill_alpha(edge, color, alpha);
            for (x, center_x) in [
                (rect.x, rect.x + radius),
                (rect.right() - radius, rect.right() - radius),
            ] {
                let corner = Rect::new(x, y, radius, radius);
                self.fill_shape(corner, color, alpha, disc(center_x, center_y, radius));
            }
        }
    }

    /// Draws the outline of a rounded rectangle, one pixel wide.
    pub fn stroke_rounded(&mut self, rect: Rect, radius: i32, color: Color, alpha: u8) {
        let radius = radius.min(rect.width / 2).min(rect.height / 2).max(1);
        let (inner_width, inner_height) = (rect.width - 2 * radius, rect.height - 2 * radius);
        for y in [rect.y, rect.bottom() - 1] {
            self.fill_alpha(Rect::new(rect.x + radius, y, inner_width, 1), color, alpha);
        }
        for x in [rect.x, rect.right() - 1] {
            self.fill_alpha(Rect::new(x, rect.y + radius, 1, inner_height), color, alpha);
        }
        for (y, center_y) in [
            (rect.y, rect.y + radius),
            (rect.bottom() - radius, rect.bottom() - radius),
        ] {
            for (x, center_x) in [
                (rect.x, rect.x + radius),
                (rect.right() - radius, rect.right() - radius),
            ] {
                let outer = disc(center_x, center_y, radius);
                let inner = disc(center_x, center_y, radius - 1);
                let corner = Rect::new(x, y, radius, radius);
                self.fill_shape(corner, color, alpha, |x, y| outer(x, y) && !inner(x, y));
            }
        }
    }

    /// Fills a circle around the pixel corner `(x, y)`.
    pub fn fill_circle(&mut self, x: i32, y: i32, radius: i32, color: Color, alpha: u8) {
        let bounds = Rect::new(x - radius, y - radius, 2 * radius, 2 * radius);
        self.fill_shape(bounds, color, alpha, disc(x, y, radius));
    }

    /// Copies the same area from another buffer of identical dimensions.
    pub fn copy_from(&mut self, source: &[Color], rect: Rect) {
        let stride = self.stride;
        self.rows(rect, |x, y, row| {
            let start = y as usize * stride + x as usize;
            row.copy_from_slice(&source[start..start + row.len()]);
        });
    }
}

/// Membership test for a circle, in the coordinates of [`Canvas::fill_shape`].
fn disc(center_x: i32, center_y: i32, radius: i32) -> impl Fn(i32, i32) -> bool {
    let (center_x, center_y, radius) = (center_x * 8, center_y * 8, radius * 8);
    move |x, y| {
        let (dx, dy) = (x - center_x, y - center_y);
        dx * dx + dy * dy <= radius * radius
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: Color = 0;
    const WHITE: Color = 0xffffff;

    fn draw(width: usize, height: usize, f: impl FnOnce(&mut Canvas)) -> Vec<Color> {
        let mut pixels = vec![BLACK; width * height];
        f(&mut Canvas::new(&mut pixels, width, height, width));
        pixels
    }

    #[test]
    fn shapes_outside_the_canvas_are_clipped() {
        let far = i32::MAX / 16;
        let pixels = draw(8, 8, |canvas| {
            canvas.fill(Rect::new(-10, -10, 5, 5), WHITE);
            canvas.fill(Rect::new(8, 0, 5, 5), WHITE);
            canvas.fill_rounded(Rect::new(far, far, 50, 50), 10, WHITE, 255);
            canvas.fill_circle(-50, 4, 10, WHITE, 255);
            canvas.fill(Rect::new(2, 2, -5, 3), WHITE);
        });
        assert!(pixels.iter().all(|&pixel| pixel == BLACK));
    }

    #[test]
    fn fill_covers_exactly_the_rectangle() {
        let pixels = draw(6, 4, |canvas| canvas.fill(Rect::new(1, 1, 3, 2), WHITE));
        for y in 0..4 {
            for x in 0..6 {
                let inside = (1..4).contains(&x) && (1..3).contains(&y);
                assert_eq!(pixels[y * 6 + x] == WHITE, inside, "at {x},{y}");
            }
        }
    }

    #[test]
    fn rounded_rectangles_are_symmetric_and_solid() {
        let pixels = draw(20, 20, |canvas| {
            canvas.fill_rounded(Rect::new(0, 0, 20, 20), 6, WHITE, 255);
        });
        for y in 0..20 {
            for x in 0..20 {
                assert_eq!(pixels[y * 20 + x], pixels[(19 - y) * 20 + (19 - x)]);
                assert_eq!(pixels[y * 20 + x], pixels[x * 20 + y]);
            }
        }
        assert_eq!(pixels[0], BLACK);
        assert!((0..20).all(|x| pixels[10 * 20 + x] == WHITE));
        assert!((6..14).all(|x| pixels[x] == WHITE));
    }

    #[test]
    fn translucent_rounded_rectangles_blend_each_pixel_once() {
        let pixels = draw(20, 20, |canvas| {
            canvas.fill_rounded(Rect::new(0, 0, 20, 20), 6, WHITE, 100);
        });
        assert_eq!(pixels[10 * 20 + 10], blend(BLACK, WHITE, 100));
        assert!(
            pixels
                .iter()
                .all(|&pixel| pixel <= blend(BLACK, WHITE, 100))
        );
    }

    #[test]
    fn masks_are_clipped_on_every_side() {
        let mask: Vec<u8> = (1..=16).map(|value| value * 15).collect();
        let whole = draw(4, 4, |canvas| canvas.blend_mask(0, 0, &mask, 4, WHITE, 255));
        for (dx, dy) in [(-2, 0), (2, 0), (0, -2), (0, 2), (-1, -3)] {
            let moved = draw(4, 4, |canvas| {
                canvas.blend_mask(dx, dy, &mask, 4, WHITE, 255)
            });
            for y in 0..4 {
                for x in 0..4 {
                    let (from_x, from_y) = (x - dx, y - dy);
                    let inside = (0..4).contains(&from_x) && (0..4).contains(&from_y);
                    let expected = if inside {
                        whole[(from_y * 4 + from_x) as usize]
                    } else {
                        BLACK
                    };
                    assert_eq!(moved[(y * 4 + x) as usize], expected);
                }
            }
        }
    }

    #[test]
    fn stride_leaves_the_padding_alone() {
        let mut pixels = vec![BLACK; 10 * 4];
        Canvas::new(&mut pixels, 6, 4, 10).fill(Rect::new(0, 0, 100, 100), WHITE);
        for (index, &pixel) in pixels.iter().enumerate() {
            assert_eq!(pixel == WHITE, index % 10 < 6);
        }
    }

    #[test]
    fn rect_union_and_intersection() {
        let a = Rect::new(0, 0, 10, 10);
        let b = Rect::new(5, 5, 10, 10);
        assert_eq!(a.intersect(&b), Rect::new(5, 5, 5, 5));
        assert_eq!(a.union(&b), Rect::new(0, 0, 15, 15));
        assert_eq!(a.union(&Rect::default()), a);
        assert!(a.intersect(&Rect::new(20, 20, 5, 5)).is_empty());
    }
}
