//! The CLOS logo, the geometric background and the icon set.
//!
//! All shapes are original and drawn by code, with integers only: the kernel
//! runs without floating-point hardware enabled.

use alloc::vec::Vec;

use clos_core::appearance::Pattern;

use crate::canvas::{Canvas, Rect};
use crate::color::{Color, blend, scale};
use crate::theme::Wallpaper;

/// Fills the whole canvas with the background of the desktop. Every pattern
/// gets more visible towards the bottom right corner, away from the text.
pub fn background(canvas: &mut Canvas, pattern: Pattern, colors: &Wallpaper) {
    match pattern {
        Pattern::Triangles => triangles(canvas, colors),
        Pattern::Waves => waves(canvas, colors),
        Pattern::Dots => dots(canvas, colors),
        Pattern::Gradient => each_pixel(canvas, |_, _, presence| {
            blend(colors.near, colors.far, presence)
        }),
        Pattern::Plain => canvas.fill(canvas.bounds(), colors.near),
    }
}

/// Sets every pixel from its position and how close it is to the bottom right
/// corner, from 0 to 255.
fn each_pixel(canvas: &mut Canvas, color: impl Fn(i32, i32, u8) -> Color) {
    let (width, height) = (canvas.width(), canvas.height());
    canvas.rows(canvas.bounds(), |_, y, row| {
        for (x, pixel) in (0..).zip(row) {
            let presence = x * 150 / width + y * 105 / height;
            *pixel = color(x, y, presence.min(255) as u8);
        }
    });
}

/// A grid of triangles in slightly different shades.
fn triangles(canvas: &mut Canvas, colors: &Wallpaper) {
    /// Height of a triangle: 128 pixels in units of 1/1024 pixel.
    const CELL_BITS: u32 = 17;
    const CELL_MASK: i32 = (1 << CELL_BITS) - 1;
    const SIN_60: i32 = 887;
    const COS_60: i32 = 512;

    each_pixel(canvas, |x, y, presence| {
        let presence = scale(presence, presence);
        let mut color = blend(colors.near, colors.far, presence);

        // Distance along the normals of the three families of lines. The
        // third is the difference of the others, so the lines always meet.
        let axes = [y * 1024, x * SIN_60 + y * COS_60, x * SIN_60 - y * COS_60];
        let [a, b, c] = axes.map(|axis| axis >> CELL_BITS);
        let noise = hash(a, b, c);
        color = if noise.is_multiple_of(23) {
            blend(color, colors.highlight, scale(50, presence))
        } else {
            blend(color, colors.shape, scale((noise % 90) as u8, presence))
        };

        let distance = axes
            .map(|axis| axis & CELL_MASK)
            .map(|offset| offset.min(CELL_MASK - offset))
            .into_iter()
            .fold(i32::MAX, i32::min);
        if distance < 1024 {
            let line = ((1024 - distance) * 70 / 1024) as u8;
            color = blend(color, colors.line, scale(line, presence));
        }
        color
    });
}

/// Layered hills with smooth edges.
fn waves(canvas: &mut Canvas, colors: &Wallpaper) {
    const LAYERS: i32 = 5;
    let (width, height) = (canvas.width(), canvas.height());
    // Edge of each layer for every column, in 1/256 pixel.
    let mut edges = Vec::with_capacity((width * LAYERS) as usize);
    for x in 0..width {
        for layer in 0..LAYERS {
            let turns = 1400 + 260 * layer;
            let swell = wave(x * turns / width + 700 * layer) * (7 - layer);
            let ripple = wave(x * turns * 2 / width + 300 * layer) * 2;
            let middle = height * (30 + 15 * layer) * 256 / 100;
            edges.push(middle + (swell + ripple) * height / 400);
        }
    }
    each_pixel(canvas, |x, y, presence| {
        let mut color = blend(colors.near, colors.far, presence);
        for layer in 0..LAYERS {
            let inside = y * 256 - edges[(x * LAYERS + layer) as usize];
            let coverage = inside.clamp(0, 255) as u8;
            let shade = blend(colors.shape, colors.highlight, (layer * 22) as u8);
            color = blend(color, shade, scale(coverage, 46));
        }
        color
    });
}

/// Smooth periodic curve from -1024 to 1024 with a period of 2048.
const fn wave(position: i32) -> i32 {
    let half = position & 1023;
    let height = 4 * half * (1024 - half) / 1024;
    if position & 1024 == 0 {
        height
    } else {
        -height
    }
}

/// A regular grid of small dots.
fn dots(canvas: &mut Canvas, colors: &Wallpaper) {
    const SPACING: i32 = 24;
    each_pixel(canvas, |x, y, presence| {
        let color = blend(colors.near, colors.far, presence);
        let (dx, dy) = (x % SPACING - SPACING / 2, y % SPACING - SPACING / 2);
        let alpha = match dx * dx + dy * dy {
            0..=2 => 200,
            3..=5 => 70,
            _ => return color,
        };
        blend(color, colors.line, scale(alpha, 60 + presence / 2))
    });
}

fn hash(a: i32, b: i32, c: i32) -> u32 {
    let mut value = (a as u32).wrapping_mul(0x9e37_79b1)
        ^ (b as u32).wrapping_mul(0x85eb_ca77)
        ^ (c as u32).wrapping_mul(0xc2b2_ae3d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x2c1b_3c6d);
    value ^ (value >> 12)
}

/// Draws the logo: a ring open to the right, the letter C, that protects a
/// core, the kernel. `reveal` animates the ring from nothing (0) to 255.
pub fn logo(
    canvas: &mut Canvas,
    center: (i32, i32),
    radius: i32,
    ring: Color,
    core: Color,
    reveal: u8,
) {
    /// Half of the opening, as a fraction of a full turn in 1/4096.
    const OPENING: i32 = 390;
    let (center_x, center_y) = (center.0 * 8, center.1 * 8);
    let outer = radius * 8;
    let inner = outer * 70 / 100;
    let reach = (2048 - OPENING) * i32::from(reveal) / 255;
    let bounds = Rect::new(center.0 - radius, center.1 - radius, 2 * radius, 2 * radius);
    if reveal > 0 {
        canvas.fill_shape(bounds, ring, 255, |x, y| {
            let (dx, dy) = (x - center_x, y - center_y);
            let distance = dx * dx + dy * dy;
            distance <= outer * outer
                && distance >= inner * inner
                && (turn(dx, dy) - 2048).abs() <= reach
        });
    }
    let core_size = outer * 30 / 100 * i32::from(reveal) / 255;
    canvas.fill_shape(bounds, core, 255, |x, y| {
        (x - center_x).abs() + (y - center_y).abs() <= core_size
    });
}

/// Direction of a vector as a value from 0 to 4095 that grows with its angle.
/// It is not proportional to the angle, but it needs no trigonometry.
fn turn(x: i32, y: i32) -> i32 {
    let sum = x.abs() + y.abs();
    if sum == 0 {
        return 0;
    }
    let part = y.abs() * 1024 / sum;
    match (x >= 0, y >= 0) {
        (true, true) => part,
        (false, true) => 2048 - part,
        (false, false) => 2048 + part,
        (true, false) => 4096 - part,
    }
}

/// Line icons on a 24 by 24 grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Terminal,
    Chip,
    Layers,
    Clock,
    Memory,
}

/// A line from one grid point to another.
type Stroke = (i32, i32, i32, i32);

impl Icon {
    const fn strokes(self) -> &'static [Stroke] {
        match self {
            Icon::Terminal => &[(5, 6, 11, 12), (11, 12, 5, 18), (13, 19, 20, 19)],
            Icon::Chip => &[
                (6, 6, 18, 6),
                (18, 6, 18, 18),
                (18, 18, 6, 18),
                (6, 18, 6, 6),
                (10, 10, 14, 10),
                (14, 10, 14, 14),
                (14, 14, 10, 14),
                (10, 14, 10, 10),
                (9, 2, 9, 6),
                (15, 2, 15, 6),
                (9, 18, 9, 22),
                (15, 18, 15, 22),
                (2, 9, 6, 9),
                (2, 15, 6, 15),
                (18, 9, 22, 9),
                (18, 15, 22, 15),
            ],
            Icon::Layers => &[
                (12, 3, 21, 8),
                (21, 8, 12, 13),
                (12, 13, 3, 8),
                (3, 8, 12, 3),
                (3, 12, 12, 17),
                (12, 17, 21, 12),
                (3, 16, 12, 21),
                (12, 21, 21, 16),
            ],
            Icon::Clock => &[
                (8, 3, 16, 3),
                (16, 3, 21, 8),
                (21, 8, 21, 16),
                (21, 16, 16, 21),
                (16, 21, 8, 21),
                (8, 21, 3, 16),
                (3, 16, 3, 8),
                (3, 8, 8, 3),
                (12, 7, 12, 12),
                (12, 12, 16, 14),
            ],
            Icon::Memory => &[
                (3, 7, 21, 7),
                (21, 7, 21, 16),
                (21, 16, 3, 16),
                (3, 16, 3, 7),
                (8, 10, 8, 13),
                (12, 10, 12, 13),
                (16, 10, 16, 13),
                (7, 16, 7, 20),
                (12, 16, 12, 20),
                (17, 16, 17, 20),
            ],
        }
    }

    /// Draws the icon into a square of `size` pixels.
    pub fn draw(self, canvas: &mut Canvas, x: i32, y: i32, size: i32, color: Color) {
        // Lines are 1.6 pixels wide: 13 units of 1/8 pixel, halved.
        const HALF_WIDTH_SQUARED_X4: i64 = 13 * 13;
        let place = |value: i32| value * size * 8 / 24;
        canvas.fill_shape(
            Rect::new(x, y, size, size),
            color,
            255,
            |sample_x, sample_y| {
                let (px, py) = (sample_x - x * 8, sample_y - y * 8);
                self.strokes().iter().any(|&(x0, y0, x1, y1)| {
                    let (ax, ay) = (place(x0), place(y0));
                    let (dx, dy) = (i64::from(place(x1) - ax), i64::from(place(y1) - ay));
                    let (qx, qy) = (i64::from(px - ax), i64::from(py - ay));
                    let length = dx * dx + dy * dy;
                    let along = qx * dx + qy * dy;
                    if along <= 0 {
                        4 * (qx * qx + qy * qy) <= HALF_WIDTH_SQUARED_X4
                    } else if along >= length {
                        let (ex, ey) = (qx - dx, qy - dy);
                        4 * (ex * ex + ey * ey) <= HALF_WIDTH_SQUARED_X4
                    } else {
                        let cross = qx * dy - qy * dx;
                        4 * cross * cross <= HALF_WIDTH_SQUARED_X4 * length
                    }
                })
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    #[test]
    fn turn_grows_around_the_circle() {
        let around = [
            (10, 0),
            (10, 10),
            (0, 10),
            (-10, 10),
            (-10, 0),
            (-10, -10),
            (0, -10),
            (10, -10),
        ];
        let turns = around.map(|(x, y)| turn(x, y));
        assert!(turns.is_sorted(), "{turns:?}");
        assert_eq!(turns[4], 2048);
    }

    #[test]
    fn logo_is_open_to_the_right_only() {
        let mut pixels = vec![0; 100 * 100];
        let mut canvas = Canvas::new(&mut pixels, 100, 100, 100);
        logo(&mut canvas, (50, 50), 40, 0xffffff, 0x00ff00, 255);
        let at = |x: usize, y: usize| pixels[y * 100 + x];
        assert_eq!(at(84, 50), 0, "opening");
        assert_eq!(at(15, 50), 0xffffff, "left");
        assert_eq!(at(50, 15), 0xffffff, "top");
        assert_eq!(at(50, 84), 0xffffff, "bottom");
        assert_eq!(at(50, 50), 0x00ff00, "core");
    }

    #[test]
    fn hidden_logo_draws_nothing() {
        let mut pixels = vec![0; 100 * 100];
        let mut canvas = Canvas::new(&mut pixels, 100, 100, 100);
        logo(&mut canvas, (50, 50), 40, 0xffffff, 0xffffff, 0);
        assert!(pixels.iter().all(|&pixel| pixel == 0));
    }

    #[test]
    fn backgrounds_work_at_any_size() {
        let colors = Theme::default().wallpaper;
        for pattern in Pattern::ALL {
            for (width, height) in [(1, 1), (320, 200), (1280, 800), (3840, 2160)] {
                let mut pixels = vec![0; width * height];
                let mut canvas = Canvas::new(&mut pixels, width, height, width);
                background(&mut canvas, pattern, &colors);
                assert!(pixels.iter().all(|&pixel| pixel != 0), "{pattern:?}");
            }
        }
    }

    #[test]
    fn waves_are_continuous() {
        for position in -5000..5000 {
            let step = wave(position + 1) - wave(position);
            assert!(step.abs() <= 5, "at {position}");
            assert!(wave(position).abs() <= 1024);
        }
    }
}
