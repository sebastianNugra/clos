//! Turns the operator's choices into every color of the interface.
//!
//! Any color can be chosen, so readability cannot depend on taste: text colors
//! are moved towards white or black until their contrast is high enough.

use clos_core::appearance::{Appearance, Mode};
use clos_core::terminal::Style;

use crate::color::{Color, blend};

/// Every color of the interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    /// Background of the boot screen, and of the desktop's bar.
    pub base: Color,
    pub wallpaper: Wallpaper,
    pub panel: Color,
    pub panel_header: Color,
    pub border: Color,
    pub shadow_alpha: u8,
    pub text: Color,
    pub strong: Color,
    pub dim: Color,
    pub accent: Color,
    pub warning: Color,
    pub error: Color,
}

/// Colors of the background.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wallpaper {
    /// At the top left and at the bottom right of the screen.
    pub near: Color,
    pub far: Color,
    /// Shapes, their outlines and the few that stand out.
    pub shape: Color,
    pub line: Color,
    pub highlight: Color,
}

const WHITE: Color = 0xff_ff_ff;
const BLACK: Color = 0x00_00_00;

impl Theme {
    pub fn new(look: &Appearance) -> Self {
        let tint = look.palette.tint;
        let accent = look.accent.unwrap_or(look.palette.accent);
        let dark = look.mode == Mode::Dark;
        let surface = |alpha: u8| {
            let plain = if dark { 0x0c_0e_10 } else { 0xfd_fd_fd };
            blend(plain, tint, alpha)
        };
        let (panel, panel_header) = if dark {
            (surface(12), surface(28))
        } else {
            (surface(3), surface(20))
        };
        let readable = |color| readable(color, [panel, panel_header], dark);
        let (base, text, strong, dim, warning, error) = if dark {
            (
                blend(0x08_0a_0c, tint, 14),
                0xdc_e0_e2,
                0xf6_f7_f8,
                0x8f_97_9b,
                0xf0_b4_5b,
                0xf4_7c_7c,
            )
        } else {
            (
                blend(0xf4_f4_f4, tint, 22),
                0x2a_30_33,
                0x10_13_15,
                0x5f_66_69,
                0x96_56_07,
                0xb9_2f_35,
            )
        };
        Self {
            base,
            wallpaper: Wallpaper::new(look, accent, base),
            panel,
            panel_header,
            border: surface(if dark { 72 } else { 84 }),
            shadow_alpha: if dark { 30 } else { 12 },
            text: readable(blend(text, tint, 16)),
            strong: readable(strong),
            dim: readable(blend(dim, tint, 40)),
            accent: readable(accent),
            warning: readable(warning),
            error: readable(error),
        }
    }

    pub const fn style(&self, style: Style) -> Color {
        match style {
            Style::Text => self.text,
            Style::Dim => self.dim,
            Style::Strong => self.strong,
            Style::Accent => self.accent,
            Style::Warning => self.warning,
            Style::Error => self.error,
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(&Appearance::default())
    }
}

impl Wallpaper {
    fn new(look: &Appearance, accent: Color, base: Color) -> Self {
        let tint = look.palette.tint;
        let Some((near, far)) = look.wallpaper else {
            return Self {
                near: base,
                far: blend(base, tint, 72),
                shape: tint,
                line: blend(tint, accent, 90),
                highlight: accent,
            };
        };
        // One color fades to a darker shade of itself.
        let far = far.unwrap_or_else(|| blend(near, BLACK, 120));
        // Shapes have to show on both colors, whatever they are.
        let contrary = if luminance(blend(near, far, 128)) > 20_000 {
            BLACK
        } else {
            WHITE
        };
        Self {
            near,
            far,
            shape: blend(far, contrary, 90),
            line: blend(far, contrary, 130),
            highlight: near,
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/linear.rs"));

/// Relative luminance as defined by WCAG, scaled to 0..=65535.
fn luminance(color: Color) -> u32 {
    let channel = |shift: u32| u32::from(LINEAR[(color >> shift & 0xff) as usize]);
    (2126 * channel(16) + 7152 * channel(8) + 722 * channel(0)) / 10_000
}

/// Whether the contrast between two colors is at least 4.6. WCAG AA asks for
/// 4.5 for normal text.
fn has_contrast(a: Color, b: Color) -> bool {
    /// 5 % of the scale, as in the formula of WCAG.
    const FLARE: u32 = 3277;
    let (a, b) = (luminance(a) + FLARE, luminance(b) + FLARE);
    a.max(b) * 10 >= a.min(b) * 46
}

/// The closest variant of `color` that can be read on all `backgrounds`.
fn readable(color: Color, backgrounds: [Color; 2], on_dark: bool) -> Color {
    let towards = if on_dark { WHITE } else { BLACK };
    (0..=255)
        .step_by(5)
        .map(|alpha| blend(color, towards, alpha))
        .find(|&candidate| {
            backgrounds
                .iter()
                .all(|&background| has_contrast(candidate, background))
        })
        .unwrap_or(towards)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clos_core::appearance::{COLORS, PALETTES};

    /// Every palette in both modes, with its own accent and with odd ones.
    fn looks() -> impl Iterator<Item = Appearance> {
        let accents = [
            None,
            Some(BLACK),
            Some(WHITE),
            Some(0xff_00_00),
            Some(0x00_00_ff),
        ];
        let named = COLORS.iter().map(|(_, _, color)| Some(*color));
        let accents: Vec<Option<Color>> = accents.into_iter().chain(named).collect();
        PALETTES.iter().flat_map(move |palette| {
            let accents = accents.clone();
            [Mode::Dark, Mode::Light].into_iter().flat_map(move |mode| {
                accents.clone().into_iter().map(move |accent| Appearance {
                    mode,
                    palette,
                    accent,
                    ..Appearance::default()
                })
            })
        })
    }

    /// Checked against the exact formula, not the integer one used above.
    fn exact_contrast(a: Color, b: Color) -> f64 {
        let luminance = |color: Color| {
            let channel = |shift: u32| {
                let value = f64::from((color >> shift) & 0xff) / 255.0;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn all_text_is_readable_with_any_color() {
        for look in looks() {
            let theme = Theme::new(&look);
            for background in [theme.panel, theme.panel_header] {
                for color in [
                    theme.text,
                    theme.strong,
                    theme.dim,
                    theme.accent,
                    theme.warning,
                    theme.error,
                ] {
                    let ratio = exact_contrast(color, background);
                    assert!(
                        ratio >= 4.5,
                        "{look:?}: {color:06x} {background:06x} {ratio:.2}"
                    );
                }
            }
        }
    }

    #[test]
    fn readable_colors_are_left_alone() {
        let look = Appearance {
            palette: &PALETTES[1],
            ..Appearance::default()
        };
        assert_eq!(Theme::new(&look).accent, PALETTES[1].accent);
    }

    #[test]
    fn wallpaper_shapes_show_on_any_color() {
        for (_, _, near) in COLORS {
            for (_, _, far) in COLORS {
                let look = Appearance {
                    wallpaper: Some((*near, Some(*far))),
                    ..Appearance::default()
                };
                let wallpaper = Theme::new(&look).wallpaper;
                assert_ne!(wallpaper.shape, wallpaper.far);
                assert_eq!((wallpaper.near, wallpaper.far), (*near, *far));
            }
        }
    }
}
