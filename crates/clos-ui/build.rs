//! Rasterises the fonts at build time, so the kernel only has to blend glyphs.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::{env, fs};

use fontdue::{Font, FontSettings};

struct Face {
    /// Name of the generated constant.
    name: &'static str,
    file: &'static str,
    size: f32,
    characters: Characters,
}

enum Characters {
    /// Printable Latin-1 plus a few symbols.
    Text,
    /// Only what a fixed string needs, for large display sizes.
    Only(&'static str),
}

const SYMBOLS: &str = "–—‘’“”•…→←↑↓×≈≤≥";

const FACES: &[Face] = &[
    Face {
        name: "UI",
        file: "Roboto-Regular.ttf",
        size: 14.0,
        characters: Characters::Text,
    },
    Face {
        name: "UI_SMALL",
        file: "Roboto-Regular.ttf",
        size: 12.5,
        characters: Characters::Text,
    },
    Face {
        name: "UI_STRONG",
        file: "Roboto-Medium.ttf",
        size: 14.0,
        characters: Characters::Text,
    },
    Face {
        name: "TITLE",
        file: "Roboto-Medium.ttf",
        size: 20.0,
        characters: Characters::Text,
    },
    Face {
        name: "MONO",
        file: "RobotoMono-Regular.ttf",
        size: 15.0,
        characters: Characters::Text,
    },
    Face {
        name: "WORDMARK",
        file: "Roboto-Light.ttf",
        size: 52.0,
        characters: Characters::Only("CLOS"),
    },
];

/// Writes the linear light of each sRGB value, which needs floating point.
fn write_linear_table(path: &std::path::Path) {
    let values: Vec<String> = (0..=255)
        .map(|value| {
            let value = f64::from(value) / 255.0;
            let linear = if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            };
            ((linear * 65535.0).round() as u16).to_string()
        })
        .collect();
    let source = format!("static LINEAR: [u16; 256] = [{}];\n", values.join(","));
    fs::write(path, source).unwrap();
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=build.rs");

    let mut source = String::new();
    let mut coverage: Vec<u8> = Vec::new();
    for face in FACES {
        let path = manifest.join("assets").join(face.file);
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let settings = FontSettings {
            scale: face.size,
            ..FontSettings::default()
        };
        let font = Font::from_bytes(bytes, settings).unwrap();
        let line = font.horizontal_line_metrics(face.size).unwrap();

        let mut characters: Vec<char> = match face.characters {
            Characters::Text => (' '..='~')
                .chain('\u{a0}'..='\u{ff}')
                .chain(SYMBOLS.chars())
                .collect(),
            Characters::Only(text) => text.chars().collect(),
        };
        characters.retain(|&character| font.has_glyph(character));
        characters.sort_unstable();
        characters.dedup();

        writeln!(
            source,
            "pub static {}: Font = Font {{ ascent: {}, line_height: {}, glyphs: &[",
            face.name,
            line.ascent.round() as i32,
            (line.ascent - line.descent + line.line_gap).round() as i32,
        )
        .unwrap();
        for character in characters {
            let (metrics, bitmap) = font.rasterize(character, face.size);
            // Distance from the baseline up to the top row of the bitmap.
            let top = metrics.ymin + metrics.height as i32;
            writeln!(
                source,
                "Glyph {{ character: {character:?}, offset: {}, width: {}, height: {}, left: {}, top: {top}, advance: {} }},",
                coverage.len(),
                metrics.width,
                metrics.height,
                metrics.xmin,
                (metrics.advance_width * 64.0).round() as i32,
            )
            .unwrap();
            coverage.extend_from_slice(&bitmap);
        }
        source.push_str("] };\n");
    }
    write_linear_table(&out.join("linear.rs"));
    fs::write(out.join("glyphs.bin"), &coverage).unwrap();
    writeln!(
        source,
        "static COVERAGE: &[u8] = include_bytes!(\"glyphs.bin\");"
    )
    .unwrap();
    fs::write(out.join("fonts.rs"), source).unwrap();
}
