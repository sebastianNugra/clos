//! What the operator can choose about the look of CLOS.
//!
//! This only holds and parses the choices. `clos-ui` turns them into colors that
//! are guaranteed to be readable and into a wallpaper.

use alloc::format;
use alloc::string::String;

/// A color as `0x00RRGGBB`.
pub type Rgb = u32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Dark,
    Light,
}

impl Mode {
    pub const fn name(self) -> &'static str {
        match self {
            Mode::Dark => "dark",
            Mode::Light => "light",
        }
    }
}

/// A ready-made combination of colors.
#[derive(Debug, PartialEq, Eq)]
pub struct Palette {
    pub name: &'static str,
    /// Another name that selects it, if it has one.
    pub alias: Option<&'static str>,
    pub description: &'static str,
    /// Gives surfaces, borders and the wallpaper their hue.
    pub tint: Rgb,
    /// Marks what is active.
    pub accent: Rgb,
}

pub static PALETTES: &[Palette] = &[
    Palette {
        name: "mint",
        alias: None,
        description: "green on blue gray",
        tint: 0x3f_80_88,
        accent: 0x4b_d8_b4,
    },
    Palette {
        name: "clay",
        alias: Some("claude"),
        description: "terracotta on warm gray, in the style of Claude",
        tint: 0x8f_7a_68,
        accent: 0xd9_77_57,
    },
    Palette {
        name: "graphite",
        alias: Some("codex"),
        description: "white on neutral gray, in the style of Codex",
        tint: 0x80_80_80,
        accent: 0xec_ec_ec,
    },
    Palette {
        name: "orange",
        alias: None,
        description: "bright orange on gray",
        tint: 0x77_74_72,
        accent: 0xff_8a_1f,
    },
    Palette {
        name: "ocean",
        alias: None,
        description: "sky blue on navy",
        tint: 0x35_68_a0,
        accent: 0x5c_b3_ff,
    },
    Palette {
        name: "violet",
        alias: None,
        description: "lilac on purple",
        tint: 0x6a_55_a8,
        accent: 0xb7_9c_ff,
    },
    Palette {
        name: "rose",
        alias: None,
        description: "pink on wine",
        tint: 0x9c_50_68,
        accent: 0xff_8f_ab,
    },
    Palette {
        name: "forest",
        alias: None,
        description: "lime on moss",
        tint: 0x55_80_48,
        accent: 0x9b_d6_6b,
    },
];

/// What is drawn behind the windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pattern {
    #[default]
    Triangles,
    Waves,
    Dots,
    Gradient,
    Plain,
}

impl Pattern {
    pub const ALL: [Pattern; 5] = [
        Pattern::Triangles,
        Pattern::Waves,
        Pattern::Dots,
        Pattern::Gradient,
        Pattern::Plain,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Pattern::Triangles => "triangles",
            Pattern::Waves => "waves",
            Pattern::Dots => "dots",
            Pattern::Gradient => "gradient",
            Pattern::Plain => "plain",
        }
    }
}

/// Colors that can be written by name, in English or Spanish.
pub const COLORS: &[(&str, &str, Rgb)] = &[
    ("red", "rojo", 0xd8_3a_3a),
    ("orange", "naranja", 0xf0_7f_22),
    ("yellow", "amarillo", 0xe8_c0_30),
    ("green", "verde", 0x3f_a8_5a),
    ("teal", "turquesa", 0x1f_a3_9a),
    ("blue", "azul", 0x2f_6f_d8),
    ("navy", "marino", 0x16_2a_56),
    ("purple", "morado", 0x7a_48_c8),
    ("pink", "rosa", 0xe8_6a_9c),
    ("brown", "cafe", 0x7a_50_34),
    ("cream", "crema", 0xf0_e8_d8),
    ("gray", "gris", 0x7c_7c_7c),
    ("black", "negro", 0x0a_0a_0a),
    ("white", "blanco", 0xf6_f6_f6),
];

/// Parses a color name or a hexadecimal value such as `ff8800` or `#f80`.
pub fn parse_color(text: &str) -> Option<Rgb> {
    let named = COLORS
        .iter()
        .find(|(english, spanish, _)| [*english, *spanish].contains(&text));
    if let Some(&(_, _, color)) = named {
        return Some(color);
    }
    let digits = text.strip_prefix('#').unwrap_or(text);
    if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(value),
        // Each digit counts twice: f80 is ff8800.
        3 => Some([8, 4, 0].iter().fold(0, |color, shift| {
            (color << 8) | (((value >> shift) & 0xf) * 0x11)
        })),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub mode: Mode,
    pub palette: &'static Palette,
    /// Replaces the accent of the palette.
    pub accent: Option<Rgb>,
    pub pattern: Pattern,
    /// Replaces the wallpaper colors of the palette: from one, or from one to
    /// another.
    pub wallpaper: Option<(Rgb, Option<Rgb>)>,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            palette: &PALETTES[0],
            accent: None,
            pattern: Pattern::default(),
            wallpaper: None,
        }
    }
}

impl Appearance {
    /// Applies names of palettes and modes. Either all of them count or none.
    pub fn set_theme<'t>(
        &mut self,
        words: impl IntoIterator<Item = &'t str>,
    ) -> Result<(), String> {
        let mut new = *self;
        for word in words {
            let palette = PALETTES
                .iter()
                .find(|palette| palette.name == word || palette.alias == Some(word));
            match (word, palette) {
                ("dark", _) => new.mode = Mode::Dark,
                ("light", _) => new.mode = Mode::Light,
                (_, Some(palette)) => {
                    new.palette = palette;
                    new.accent = None;
                }
                _ => return Err(format!("There is no theme called {word}.")),
            }
        }
        *self = new;
        Ok(())
    }

    /// Changes the accent color. `default` goes back to the palette's.
    pub fn set_accent(&mut self, word: &str) -> Result<(), String> {
        self.accent = match word {
            "default" => None,
            word => Some(parse_color(word).ok_or_else(|| not_a_color(word))?),
        };
        Ok(())
    }

    /// Applies a pattern and up to two colors, in any order. `default` goes
    /// back to the wallpaper of the palette.
    pub fn set_wallpaper<'t>(
        &mut self,
        words: impl IntoIterator<Item = &'t str>,
    ) -> Result<(), String> {
        let mut new = *self;
        let mut colors = None;
        for word in words {
            let pattern = Pattern::ALL
                .into_iter()
                .find(|pattern| pattern.name() == word);
            if word == "default" {
                new.pattern = Pattern::default();
                new.wallpaper = None;
            } else if let Some(pattern) = pattern {
                new.pattern = pattern;
            } else {
                let color = parse_color(word).ok_or_else(|| not_a_color(word))?;
                colors = Some(match colors {
                    None => (color, None),
                    Some((first, None)) => (first, Some(color)),
                    Some(_) => return Err(String::from("A wallpaper has two colors at most.")),
                });
            }
        }
        new.wallpaper = colors.or(new.wallpaper);
        *self = new;
        Ok(())
    }
}

fn not_a_color(word: &str) -> String {
    format!("{word} is not a color. Use a name or a value like ff8800.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_by_name_and_value() {
        assert_eq!(parse_color("orange"), parse_color("naranja"));
        for (text, expected) in [
            ("ff8800", Some(0xff8800)),
            ("#FF8800", Some(0xff8800)),
            ("#f80", Some(0xff8800)),
            ("000", Some(0)),
            ("", None),
            ("#", None),
            ("ff88", None),
            ("ff88001", None),
            ("+f8800", None),
            ("ñññ", None),
            ("mauve", None),
        ] {
            assert_eq!(parse_color(text), expected, "{text}");
        }
    }

    #[test]
    fn names_are_unique() {
        let names = || {
            PALETTES
                .iter()
                .flat_map(|palette| [Some(palette.name), palette.alias])
                .flatten()
        };
        for name in names() {
            assert_eq!(names().filter(|other| *other == name).count(), 1, "{name}");
            assert!(!["dark", "light"].contains(&name));
        }
        for pattern in Pattern::ALL {
            assert_eq!(parse_color(pattern.name()), None);
        }
    }

    #[test]
    fn themes_combine_palette_and_mode() {
        let mut look = Appearance::default();
        look.set_accent("pink").unwrap();
        look.set_theme(["light"]).unwrap();
        assert!(look.accent.is_some(), "the mode keeps the accent");
        look.set_theme(["claude", "dark"]).unwrap();
        assert_eq!((look.palette.name, look.mode), ("clay", Mode::Dark));
        assert_eq!(look.accent, None);
        let before = look;
        assert!(look.set_theme(["ocean", "nonsense"]).is_err());
        assert_eq!(look, before, "a mistake changes nothing");
    }

    #[test]
    fn wallpapers_take_a_pattern_and_colors() {
        let mut look = Appearance::default();
        look.set_wallpaper(["orange", "waves", "#777777"]).unwrap();
        assert_eq!(look.pattern, Pattern::Waves);
        let both = Some((parse_color("orange").unwrap(), Some(0x777777)));
        assert_eq!(look.wallpaper, both);
        look.set_wallpaper(["dots"]).unwrap();
        assert_eq!((look.pattern, look.wallpaper), (Pattern::Dots, both));
        look.set_wallpaper(["blue"]).unwrap();
        assert_eq!(look.wallpaper, Some((0x2f6fd8, None)));
        assert!(look.set_wallpaper(["red", "green", "blue"]).is_err());
        look.set_wallpaper(["default"]).unwrap();
        assert_eq!(look, Appearance::default());
    }
}
