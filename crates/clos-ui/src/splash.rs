//! Boot screen.

use crate::art;
use crate::canvas::{Canvas, Rect};
use crate::font;
use crate::theme::Theme;

/// How long the logo takes to appear, in milliseconds.
pub const REVEAL_MS: u64 = 700;

/// What the boot screen shows at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Splash<'a> {
    pub elapsed_ms: u64,
    /// Boot steps completed, out of `steps`.
    pub done: usize,
    pub steps: usize,
    pub message: &'a str,
}

/// Area that changes while the boot screen is visible.
fn stage(canvas: &Canvas) -> Rect {
    let (width, height) = (360, 300);
    Rect::new(
        (canvas.width() - width) / 2,
        (canvas.height() - height) / 2,
        width,
        height,
    )
}

impl Splash<'_> {
    /// Paints the empty background. Needed once, before the first [`draw`](Self::draw).
    pub fn prepare(canvas: &mut Canvas, theme: &Theme) {
        canvas.fill(canvas.bounds(), theme.base);
    }

    /// Draws one frame and returns the area that changed.
    pub fn draw(&self, canvas: &mut Canvas, theme: &Theme) -> Rect {
        let stage = stage(canvas);
        let center = stage.x + stage.width / 2;
        canvas.fill(stage, theme.base);

        let reveal = ease_out(self.elapsed_ms, REVEAL_MS);
        art::logo(
            canvas,
            (center, stage.y + 70),
            56,
            theme.strong,
            theme.accent,
            reveal,
        );

        let name = "CLOS";
        let name_alpha = ease_out(self.elapsed_ms.saturating_sub(REVEAL_MS / 3), REVEAL_MS);
        let name_x = center - font::WORDMARK.measure(name) / 2;
        font::WORDMARK.draw_alpha(
            canvas,
            name_x,
            stage.y + 146,
            name,
            theme.strong,
            name_alpha,
        );

        let bar = Rect::new(center - 90, stage.y + 240, 180, 3);
        canvas.fill(bar, theme.border);
        let filled = bar.width * self.done as i32 / self.steps.max(1) as i32;
        canvas.fill(Rect::new(bar.x, bar.y, filled, bar.height), theme.accent);

        let message = font::UI_SMALL.fit(self.message, stage.width);
        let message_x = center - font::UI_SMALL.measure(message) / 2;
        font::UI_SMALL.draw(canvas, message_x, stage.y + 258, message, theme.dim);
        stage
    }
}

/// Moves from 0 to 255 over `duration`, slowing down towards the end.
pub fn ease_out(elapsed: u64, duration: u64) -> u8 {
    let left = 255 - (elapsed.min(duration) * 255 / duration.max(1)) as u32;
    (255 - left * left / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeKind;

    #[test]
    fn easing_covers_the_whole_range() {
        assert_eq!(ease_out(0, 500), 0);
        assert_eq!(ease_out(500, 500), 255);
        assert_eq!(ease_out(u64::MAX, 500), 255);
        let values: Vec<u8> = (0..=500).map(|ms| ease_out(ms, 500)).collect();
        assert!(values.is_sorted());
    }

    #[test]
    fn draws_on_small_screens() {
        let theme = ThemeKind::Dark.theme();
        let mut pixels = vec![0; 320 * 200];
        let mut canvas = Canvas::new(&mut pixels, 320, 200, 320);
        Splash::prepare(&mut canvas, theme);
        let splash = Splash {
            elapsed_ms: 5000,
            done: 3,
            steps: 0,
            message: "A message",
        };
        splash.draw(&mut canvas, theme);
    }
}
