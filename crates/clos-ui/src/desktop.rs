//! The desktop: status bar, terminal window and system panel.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use clos_core::appearance::Appearance;
use clos_core::format::size;
use clos_core::system::{Meter, Service, ServiceState};
use clos_core::terminal::Terminal;

use crate::art::{self, Icon};
use crate::canvas::{Canvas, Rect};
use crate::color::{Color, scale};
use crate::font;
use crate::terminal::TerminalView;
use crate::theme::Theme;

const GAP: i32 = 28;
const BAR_HEIGHT: i32 = 34;
const HEADER_HEIGHT: i32 = 36;
const RADIUS: i32 = 10;
const SIDE_WIDTH: i32 = 304;
/// Room for eight services. The rest of the column shows the wallpaper.
const SERVICES_HEIGHT: i32 = HEADER_HEIGHT + 24 + 8 * 24;
/// Narrower screens show the terminal only.
const MIN_WIDTH_FOR_SIDE: i32 = 1000;
/// Lower screens leave the services out of the system panel.
const MIN_HEIGHT_FOR_SERVICES: i32 = 640;

/// Everything the desktop shows besides the terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemView {
    pub clock: String,
    pub uptime: String,
    /// Label and value of each fact about the machine.
    pub facts: Vec<(&'static str, String)>,
    pub memory: Meter,
    pub heap: Meter,
    pub services: Vec<Service>,
}

struct Layout {
    bar: Rect,
    window: Rect,
    system: Option<Rect>,
    services: Option<Rect>,
}

impl Layout {
    fn new(width: i32, height: i32) -> Self {
        let bar = Rect::new(0, 0, width, BAR_HEIGHT);
        let top = BAR_HEIGHT + GAP;
        let content_height = height - top - GAP;
        if width < MIN_WIDTH_FOR_SIDE {
            let window = Rect::new(GAP, top, width - 2 * GAP, content_height);
            return Self {
                bar,
                window,
                system: None,
                services: None,
            };
        }
        let side_x = width - GAP - SIDE_WIDTH;
        let window = Rect::new(GAP, top, side_x - 2 * GAP, content_height);
        let (system_height, services) = if height >= MIN_HEIGHT_FOR_SERVICES {
            let system_height = 322;
            let y = top + system_height + GAP;
            let services = Rect::new(
                side_x,
                y,
                SIDE_WIDTH,
                (content_height - system_height - GAP).min(SERVICES_HEIGHT),
            );
            (system_height, Some(services))
        } else {
            (content_height, None)
        };
        Self {
            bar,
            window,
            system: Some(Rect::new(side_x, top, SIDE_WIDTH, system_height)),
            services,
        }
    }
}

pub struct Desktop {
    layout: Layout,
    appearance: Appearance,
    theme: Theme,
    /// The background without anything on it, to repaint translucent areas.
    wallpaper: Vec<Color>,
    terminal: TerminalView,
    /// Content of the system areas as last painted.
    shown: Option<SystemView>,
    shown_scroll: Option<usize>,
}

impl Desktop {
    pub fn new(width: usize, height: usize, appearance: Appearance) -> Self {
        let layout = Layout::new(width as i32, height as i32);
        let window = layout.window;
        let text = Rect::new(
            window.x + 16,
            window.y + HEADER_HEIGHT + 12,
            window.width - 32,
            window.height - HEADER_HEIGHT - 24,
        );
        let mut desktop = Self {
            layout,
            appearance,
            theme: Theme::new(&appearance),
            wallpaper: vec![0; width * height],
            terminal: TerminalView::new(text),
            shown: None,
            shown_scroll: None,
        };
        desktop.paint_wallpaper(width, height);
        desktop
    }

    /// Size of the terminal in characters.
    pub fn terminal_size(&self) -> (usize, usize) {
        self.terminal.size()
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    /// Changes the look. The next step has to be [`draw`](Self::draw).
    pub fn set_appearance(&mut self, appearance: Appearance, width: usize, height: usize) {
        self.appearance = appearance;
        self.theme = Theme::new(&appearance);
        self.paint_wallpaper(width, height);
    }

    fn paint_wallpaper(&mut self, width: usize, height: usize) {
        let mut canvas = Canvas::new(&mut self.wallpaper, width, height, width);
        art::background(&mut canvas, self.appearance.pattern, &self.theme.wallpaper);
    }

    /// Paints the whole screen.
    pub fn draw(&mut self, canvas: &mut Canvas, terminal: &Terminal, view: &SystemView) {
        let theme = &self.theme.clone();
        canvas.copy_from(&self.wallpaper, canvas.bounds());
        panel(
            canvas,
            theme,
            self.layout.window,
            Icon::Terminal,
            "Terminal",
        );
        if let Some(rect) = self.layout.system {
            panel(canvas, theme, rect, Icon::Chip, "System");
        }
        if let Some(rect) = self.layout.services {
            panel(canvas, theme, rect, Icon::Layers, "Services");
        }
        self.shown = None;
        self.shown_scroll = None;
        self.terminal.invalidate();
        self.update_terminal(canvas, terminal, true);
        self.update_system(canvas, view, |_| {});
    }

    /// Repaints what changed in the terminal window and returns that area.
    pub fn update_terminal(
        &mut self,
        canvas: &mut Canvas,
        terminal: &Terminal,
        cursor_on: bool,
    ) -> Rect {
        let theme = &self.theme.clone();
        let mut damage = Rect::default();
        let scroll = terminal.scrolled_back();
        if self.shown_scroll != Some(scroll) {
            self.shown_scroll = Some(scroll);
            let window = self.layout.window;
            damage = Rect::new(window.right() - 216, window.y + 8, 200, 20);
            canvas.fill(damage, theme.panel_header);
            let hint = if scroll > 0 {
                alloc::format!("{scroll} lines back")
            } else {
                String::from("PgUp / PgDn to scroll")
            };
            let color = if scroll > 0 { theme.warning } else { theme.dim };
            font::UI_SMALL.draw_right(canvas, damage.right(), damage.y + 3, &hint, color);
        }
        damage.union(&self.terminal.draw(canvas, theme, terminal, cursor_on))
    }

    /// Repaints the parts of the bar and the panels whose content changed and
    /// calls `damaged` with each of those areas.
    pub fn update_system(
        &mut self,
        canvas: &mut Canvas,
        view: &SystemView,
        mut damaged: impl FnMut(Rect),
    ) {
        let theme = &self.theme.clone();
        let shown = self.shown.take();
        let shown = shown.as_ref();
        if shown.is_none_or(|old| old.clock != view.clock || old.memory != view.memory) {
            self.draw_bar(canvas, theme, view);
            damaged(self.layout.bar);
        }
        if let Some(rect) = self.layout.system
            && shown.is_none_or(|old| {
                (&old.uptime, &old.facts, old.memory, old.heap)
                    != (&view.uptime, &view.facts, view.memory, view.heap)
            })
        {
            damaged(draw_system(canvas, theme, rect, view));
        }
        if let Some(rect) = self.layout.services
            && shown.is_none_or(|old| old.services != view.services)
        {
            damaged(draw_services(canvas, theme, rect, view));
        }
        self.shown = Some(view.clone());
    }

    fn draw_bar(&self, canvas: &mut Canvas, theme: &Theme, view: &SystemView) {
        let bar = self.layout.bar;
        canvas.copy_from(&self.wallpaper, bar);
        canvas.fill_alpha(bar, theme.panel, 225);
        canvas.fill(
            Rect::new(bar.x, bar.bottom() - 1, bar.width, 1),
            theme.border,
        );

        let text_y = bar.y + 8;
        art::logo(
            canvas,
            (GAP + 9, bar.y + 17),
            9,
            theme.strong,
            theme.accent,
            255,
        );
        let end = font::UI_STRONG.draw(canvas, GAP + 27, text_y, "CLOS", theme.strong);
        font::UI.draw(
            canvas,
            end + 8,
            text_y,
            env!("CARGO_PKG_VERSION"),
            theme.dim,
        );

        let clock_x = (bar.width - font::UI_STRONG.measure(&view.clock)) / 2;
        font::UI_STRONG.draw(canvas, clock_x, text_y, &view.clock, theme.text);

        let memory = alloc::format!("{} free", size(view.memory.free()));
        let memory_x = bar.width - GAP - font::UI.measure(&memory);
        font::UI.draw(canvas, memory_x, text_y, &memory, theme.text);
        Icon::Memory.draw(canvas, memory_x - 24, bar.y + 9, 16, theme.dim);
    }
}

/// Paints an empty panel: shadow, frame and title.
///
/// Smooth corners blend with what is below them, so this must only run as part
/// of a full repaint. Updates repaint the content area alone.
fn panel(canvas: &mut Canvas, theme: &Theme, rect: Rect, icon: Icon, title: &str) {
    const SHADOW: i32 = 14;
    for distance in 1..=SHADOW {
        let fade = ((SHADOW - distance + 1) * 255 / SHADOW) as u8;
        let alpha = scale(theme.shadow_alpha, scale(fade, fade));
        let ring = rect.inset(-distance);
        let ring = Rect::new(ring.x, ring.y + 3, ring.width, ring.height);
        canvas.stroke_rounded(ring, RADIUS + distance, 0x000000, alpha);
    }
    canvas.fill_rounded(rect, RADIUS, theme.panel, 255);

    let inner = Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, HEADER_HEIGHT - 1);
    // Round at the top, square at the bottom.
    canvas.fill_rounded(inner, RADIUS - 1, theme.panel_header, 255);
    let lower = Rect::new(
        inner.x,
        inner.y + RADIUS,
        inner.width,
        inner.height - RADIUS,
    );
    canvas.fill(lower, theme.panel_header);
    canvas.fill(
        Rect::new(inner.x, inner.bottom(), inner.width, 1),
        theme.border,
    );
    icon.draw(canvas, inner.x + 14, inner.y + 10, 16, theme.accent);
    font::UI_STRONG.draw(canvas, inner.x + 40, inner.y + 9, title, theme.strong);
    canvas.stroke_rounded(rect, RADIUS, theme.border, 255);
}

/// Clears a panel below its header and returns the area for its content.
fn body(canvas: &mut Canvas, theme: &Theme, rect: Rect) -> Rect {
    let content = Rect::new(
        rect.x + 16,
        rect.y + HEADER_HEIGHT + 12,
        rect.width - 32,
        rect.height - HEADER_HEIGHT - 24,
    );
    canvas.fill(content, theme.panel);
    content
}

fn draw_system(canvas: &mut Canvas, theme: &Theme, rect: Rect, view: &SystemView) -> Rect {
    let area = body(canvas, theme, rect);
    let mut y = area.y;
    let uptime = ("Uptime", view.uptime.clone());
    for (label, value) in view.facts.iter().chain([&uptime]) {
        let label_end = font::UI.draw(canvas, area.x, y, label, theme.dim);
        let value = font::UI.fit(value, area.right() - label_end - 14);
        font::UI.draw_right(canvas, area.right(), y, value, theme.text);
        y += 24;
    }
    y += 8;
    for (label, meter) in [("Memory", view.memory), ("Kernel heap", view.heap)] {
        font::UI.draw(canvas, area.x, y, label, theme.dim);
        let amount = alloc::format!("{} of {}", size(meter.used), size(meter.total));
        font::UI.draw_right(canvas, area.right(), y, &amount, theme.text);
        let track = Rect::new(area.x, y + 21, area.width, 6);
        canvas.fill_rounded(track, 3, theme.border, 255);
        let filled = (track.width as u64 * meter.used).checked_div(meter.total);
        let filled = (filled.unwrap_or(0) as i32).clamp(6, track.width);
        let color = if meter.is_nearly_full() {
            theme.warning
        } else {
            theme.accent
        };
        canvas.fill_rounded(
            Rect::new(track.x, track.y, filled, track.height),
            3,
            color,
            255,
        );
        y += 42;
    }
    area
}

fn draw_services(canvas: &mut Canvas, theme: &Theme, rect: Rect, view: &SystemView) -> Rect {
    let area = body(canvas, theme, rect);
    let mut y = area.y;
    for service in &view.services {
        if y + 20 > area.bottom() {
            break;
        }
        let (dot, text) = match service.state {
            ServiceState::Running => (theme.accent, theme.text),
            ServiceState::Off => (theme.warning, theme.text),
            ServiceState::Planned => (theme.border, theme.dim),
        };
        canvas.fill_circle(area.x + 5, y + 9, 4, dot, 255);
        font::UI.draw(canvas, area.x + 20, y, service.name, text);
        font::UI_SMALL.draw_right(canvas, area.right(), y + 1, service.state.name(), theme.dim);
        y += 24;
    }
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> SystemView {
        SystemView {
            clock: "12:00".into(),
            uptime: "1 min".into(),
            facts: vec![(
                "CPU",
                "A processor with an extremely long marketing name".into(),
            )],
            memory: Meter {
                used: 10,
                total: 100,
            },
            heap: Meter { used: 0, total: 0 },
            services: vec![
                Service {
                    name: "Events",
                    detail: "",
                    state: ServiceState::Running,
                },
                Service {
                    name: "Network",
                    detail: "",
                    state: ServiceState::Planned,
                },
            ],
        }
    }

    #[test]
    fn panels_fit_and_do_not_overlap() {
        for (width, height) in [
            (640, 480),
            (800, 600),
            (1024, 768),
            (1280, 800),
            (3840, 2160),
        ] {
            let layout = Layout::new(width, height);
            let screen = Rect::new(0, 0, width, height);
            let areas: Vec<Rect> = [
                Some(layout.bar),
                Some(layout.window),
                layout.system,
                layout.services,
            ]
            .into_iter()
            .flatten()
            .collect();
            for (index, area) in areas.iter().enumerate() {
                assert!(!area.is_empty());
                assert_eq!(area.intersect(&screen), *area, "{width}x{height}");
                for other in &areas[index + 1..] {
                    assert!(area.intersect(other).is_empty(), "{width}x{height}");
                }
            }
        }
    }

    #[test]
    fn updates_only_touch_what_they_report() {
        let (width, height) = (1280, 800);
        let mut desktop = Desktop::new(width, height, Appearance::default());
        let (columns, rows) = desktop.terminal_size();
        let mut terminal = Terminal::new(columns, rows);
        let mut pixels = vec![0; width * height];
        let mut state = view();
        let mut canvas = Canvas::new(&mut pixels, width, height, width);
        desktop.draw(&mut canvas, &terminal, &state);

        let mut damage = Vec::new();
        desktop.update_system(&mut canvas, &state, |rect| damage.push(rect));
        assert!(damage.is_empty(), "nothing changed");

        let before = pixels.clone();
        state.clock = "12:01".into();
        state.uptime = "2 min".into();
        let mut canvas = Canvas::new(&mut pixels, width, height, width);
        desktop.update_system(&mut canvas, &state, |rect| damage.push(rect));
        terminal.set_input("ls", 2);
        damage.push(desktop.update_terminal(&mut canvas, &terminal, true));
        for (index, (old, new)) in before.iter().zip(&pixels).enumerate() {
            let pixel = Rect::new((index % width) as i32, (index / width) as i32, 1, 1);
            if old != new {
                assert!(damage.iter().any(|rect| !rect.intersect(&pixel).is_empty()));
            }
        }
    }

    #[test]
    fn partial_updates_match_a_full_repaint() {
        let mut look = Appearance::default();
        look.set_theme(["clay", "light"]).unwrap();
        let (width, height) = (1280, 800);
        let mut desktop = Desktop::new(width, height, look);
        let (columns, rows) = desktop.terminal_size();
        let mut terminal = Terminal::new(columns, rows);
        let mut pixels = vec![0; width * height];
        let mut state = view();
        let mut canvas = Canvas::new(&mut pixels, width, height, width);
        desktop.draw(&mut canvas, &terminal, &state);
        state.clock = "23:59".into();
        state.memory.used = 95;
        state.services[1].state = ServiceState::Running;
        terminal.set_input("echo", 4);
        desktop.update_system(&mut canvas, &state, |_| {});
        desktop.update_terminal(&mut canvas, &terminal, true);

        let mut fresh = vec![0; width * height];
        let mut canvas = Canvas::new(&mut fresh, width, height, width);
        desktop.draw(&mut canvas, &terminal, &state);
        assert!(pixels == fresh);
    }
}
