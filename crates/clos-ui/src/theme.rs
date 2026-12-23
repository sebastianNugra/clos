//! Color palettes.

use clos_core::terminal::Style;

use crate::color::Color;

/// Which palette is in use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeKind {
    #[default]
    Dark,
    Light,
}

/// Every color of the interface.
#[derive(Debug, PartialEq, Eq)]
pub struct Theme {
    /// Background at the top left and the bottom right of the screen.
    pub base: Color,
    pub base_far: Color,
    /// Facets and lines of the geometric background.
    pub facet: Color,
    pub line: Color,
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

static DARK: Theme = Theme {
    base: 0x0b1014,
    base_far: 0x111c22,
    facet: 0x2b4a52,
    line: 0x4f8088,
    panel: 0x0f161b,
    panel_header: 0x141d23,
    border: 0x2a3840,
    shadow_alpha: 30,
    text: 0xd3dee1,
    strong: 0xf4f8f8,
    dim: 0x82949c,
    accent: 0x4bd8b4,
    warning: 0xf0b45b,
    error: 0xf47c7c,
};

static LIGHT: Theme = Theme {
    base: 0xf0f3f2,
    base_far: 0xdfe7e5,
    facet: 0xb4cbc6,
    line: 0x8fb0a9,
    panel: 0xfcfdfd,
    panel_header: 0xf1f5f4,
    border: 0xc6d1ce,
    shadow_alpha: 12,
    text: 0x27343a,
    strong: 0x0d1619,
    dim: 0x5b6b72,
    accent: 0x0a7d65,
    warning: 0x965607,
    error: 0xb92f35,
};

impl ThemeKind {
    pub fn theme(self) -> &'static Theme {
        match self {
            ThemeKind::Dark => &DARK,
            ThemeKind::Light => &LIGHT,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            ThemeKind::Dark => "dark",
            ThemeKind::Light => "light",
        }
    }
}

impl Theme {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color) -> f64 {
        let channel = |shift: u32| {
            let value = f64::from((color >> shift) & 0xff) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: Color, b: Color) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// WCAG AA asks for a contrast of at least 4.5 for normal text.
    #[test]
    fn all_text_is_readable() {
        for kind in [ThemeKind::Dark, ThemeKind::Light] {
            let theme = kind.theme();
            for background in [theme.panel, theme.panel_header] {
                for color in [
                    theme.text,
                    theme.strong,
                    theme.dim,
                    theme.accent,
                    theme.warning,
                    theme.error,
                ] {
                    let ratio = contrast(color, background);
                    assert!(
                        ratio >= 4.5,
                        "{kind:?} {color:06x} on {background:06x}: {ratio:.2}"
                    );
                }
            }
        }
    }
}
