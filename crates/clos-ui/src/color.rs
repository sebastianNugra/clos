//! Colors are plain `0x00RRGGBB` values, the native format of the buffers.

pub type Color = u32;

/// Mixes `over` onto `under`. An alpha of 0 keeps `under`, 255 gives `over`.
#[inline]
pub const fn blend(under: Color, over: Color, alpha: u8) -> Color {
    // Maps 0..=255 to 0..=256 so that both ends are exact.
    let a = alpha as u32 + (alpha >> 7) as u32;
    let b = 256 - a;
    let red_blue = ((over & 0xff00ff) * a + (under & 0xff00ff) * b) >> 8;
    let green = ((over & 0x00ff00) * a + (under & 0x00ff00) * b) >> 8;
    (red_blue & 0xff00ff) | (green & 0x00ff00)
}

/// Scales an alpha value by another one.
#[inline]
pub const fn scale(alpha: u8, by: u8) -> u8 {
    ((alpha as u32 * by as u32 + 127) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_is_exact_at_both_ends() {
        for color in [0x000000, 0xffffff, 0x123456, 0xff00ff, 0x00ff00] {
            assert_eq!(blend(0x9a8b7c, color, 255), color);
            assert_eq!(blend(color, 0x9a8b7c, 0), color);
        }
    }

    #[test]
    fn blend_does_not_leak_between_channels() {
        assert_eq!(blend(0x000000, 0xffffff, 128) & 0xff000000, 0);
        let half = blend(0x000000, 0x00ff00, 128);
        assert_eq!(half & 0xff00ff, 0);
        assert!((0x7f..=0x81).contains(&(half >> 8)));
    }

    #[test]
    fn blending_equal_colors_changes_nothing() {
        for alpha in 0..=255 {
            assert_eq!(blend(0x4080c0, 0x4080c0, alpha), 0x4080c0);
        }
    }
}
