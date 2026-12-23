//! The screen: an off-screen buffer that is copied to the framebuffer.

use alloc::vec;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use clos_ui::canvas::{Canvas, Rect};
use clos_ui::color::{Color, blend};
use clos_ui::crash;
use clos_ui::splash::ease_out;
use spin::Once;

use crate::arch::timer;
use crate::boot::FramebufferInfo;

/// Kept apart from [`Screen`] so that a panic can always reach it.
static FRAMEBUFFER: Once<FramebufferInfo> = Once::new();

/// Owns the framebuffer during normal operation.
pub struct Screen {
    info: FramebufferInfo,
    pixels: Vec<Color>,
}

impl Screen {
    /// Bytes of heap that a screen of this size needs, including the copies
    /// made by the desktop and by transitions.
    pub fn heap_needed(info: &FramebufferInfo) -> usize {
        info.width * info.height * size_of::<Color>() * 3
    }

    /// Takes over the framebuffer. There must be only one `Screen`.
    pub fn new(info: FramebufferInfo) -> Self {
        FRAMEBUFFER.call_once(|| info);
        Self {
            info,
            pixels: vec![0; info.width * info.height],
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.info.width, self.info.height)
    }

    /// Surface to draw on. Nothing is visible until it is presented.
    pub fn canvas(&mut self) -> Canvas<'_> {
        let (width, height) = self.size();
        Canvas::new(&mut self.pixels, width, height, width)
    }

    fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.info.width as i32, self.info.height as i32)
    }

    /// Copies an area to the visible screen.
    pub fn present(&self, rect: Rect) {
        let visible = rect.intersect(&self.bounds());
        for y in visible.y..visible.bottom() {
            let start = y as usize * self.info.width + visible.x as usize;
            let row = &self.pixels[start..start + visible.width as usize];
            self.write_row(visible.x as usize, y as usize, row);
        }
    }

    pub fn present_all(&self) {
        self.present(self.bounds());
    }

    /// Copy of the current content, to use with [`fade_from`](Self::fade_from).
    pub fn snapshot(&self) -> Vec<Color> {
        self.pixels.clone()
    }

    /// Fades from an older snapshot to the current content.
    pub fn fade_from(&self, old: &[Color], duration_ms: u64) {
        let width = self.info.width;
        let mut mixed = vec![0; width];
        let start = timer::uptime_ms();
        loop {
            let elapsed = timer::uptime_ms() - start;
            if elapsed >= duration_ms {
                break;
            }
            let alpha = ease_out(elapsed, duration_ms);
            let rows = old.chunks_exact(width).zip(self.pixels.chunks_exact(width));
            for (y, (old_row, new_row)) in rows.enumerate() {
                for ((pixel, &from), &to) in mixed.iter_mut().zip(old_row).zip(new_row) {
                    *pixel = blend(from, to, alpha);
                }
                self.write_row(0, y, &mixed);
            }
            timer::sleep_ms(8);
        }
        self.present_all();
    }

    /// Writes pixels to the framebuffer, converting them to its channel order.
    fn write_row(&self, x: usize, y: usize, row: &[Color]) {
        let info = &self.info;
        assert!(x + row.len() <= info.width && y < info.height);
        // SAFETY: the assertion keeps the row inside the framebuffer, whose
        // geometry was validated at boot, and `Screen` is its only user.
        let target = unsafe { info.address.add(y * info.pitch + x * 4).cast::<u32>() };
        if (info.red_shift, info.green_shift, info.blue_shift) == (16, 8, 0) {
            // SAFETY: as above. The buffers cannot overlap: one is heap memory.
            unsafe { target.copy_from_nonoverlapping(row.as_ptr(), row.len()) };
            return;
        }
        for (index, &color) in row.iter().enumerate() {
            let value = (color >> 16 & 0xff) << info.red_shift
                | (color >> 8 & 0xff) << info.green_shift
                | (color & 0xff) << info.blue_shift;
            // SAFETY: as above.
            unsafe { target.add(index).write(value) };
        }
    }
}

/// Fixed-size text buffer: the panic path must not allocate.
struct Text {
    bytes: [u8; 512],
    length: usize,
}

impl Text {
    fn format(args: fmt::Arguments) -> Self {
        let mut text = Self {
            bytes: [0; 512],
            length: 0,
        };
        let _ = text.write_fmt(args);
        text
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).unwrap_or("")
    }
}

impl Write for Text {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for character in text.chars() {
            let end = self.length + character.len_utf8();
            let slot = self.bytes.get_mut(self.length..end).ok_or(fmt::Error)?;
            character.encode_utf8(slot);
            self.length = end;
        }
        Ok(())
    }
}

/// Replaces the whole screen with an error message.
///
/// # Safety
///
/// Only for the panic path: interrupts disabled and no return to normal code,
/// so that nothing else uses the framebuffer any more.
pub unsafe fn show_panic(title: &str, message: fmt::Arguments, details: fmt::Arguments) {
    let Some(info) = FRAMEBUFFER.get() else {
        return;
    };
    let stride = info.pitch / 4;
    // SAFETY: the geometry was validated at boot, the memory stays mapped, and
    // per this function's contract nobody else accesses it.
    let pixels = unsafe {
        core::slice::from_raw_parts_mut(info.address.cast::<u32>(), stride * info.height)
    };
    let mut canvas = Canvas::new(pixels, info.width, info.height, stride);
    let (message, details) = (Text::format(message), Text::format(details));
    crash::draw(&mut canvas, title, message.as_str(), details.as_str());
}
