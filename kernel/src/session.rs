//! The interactive session: turns key presses into commands and keeps the
//! desktop up to date.

use alloc::format;
use alloc::string::String;

use clos_core::format::{DateTime, duration};
use clos_core::input::Key;
use clos_core::keyboard::Decoder;
use clos_core::line::{LineEditor, LineEvent};
use clos_core::shell::{Effect, Shell};
use clos_core::system::System;
use clos_core::terminal::{Output, Style, Terminal};
use clos_ui::desktop::{Desktop, SystemView};
use clos_ui::splash::Splash;
use clos_ui::theme::ThemeKind;

use crate::arch::{self, power, timer};
use crate::display::Screen;
use crate::drivers::keyboard;
use crate::log;
use crate::machine::Machine;
use crate::serial;

const BLINK_MS: u64 = 530;
const REFRESH_MS: u64 = 1000;
const FADE_MS: u64 = 350;

pub struct Session {
    screen: Screen,
    machine: Machine,
    desktop: Desktop,
    terminal: Terminal,
    editor: LineEditor,
    shell: Shell,
    decoder: Decoder,
    /// Copies the terminal to the serial log, for automated tests.
    mirror: bool,
    last_key_ms: u64,
    next_refresh_ms: u64,
    cursor_shown: bool,
}

/// Writes to the terminal and, if asked to, to the serial log.
struct Printer<'a> {
    terminal: &'a mut Terminal,
    mirror: bool,
}

impl Output for Printer<'_> {
    fn write(&mut self, style: Style, text: &str) {
        self.terminal.write(style, text);
        if self.mirror {
            serial::write(format_args!("{text}"));
        }
    }
}

impl Session {
    /// Prepares the desktop and fades it in over what is on screen.
    pub fn start(screen: Screen, machine: Machine, shell: Shell, mirror: bool) -> Self {
        let (width, height) = screen.size();
        let desktop = Desktop::new(width, height, ThemeKind::default());
        let (columns, rows) = desktop.terminal_size();
        // The desktop is drawn off-screen while the old image stays visible.
        let old = screen.snapshot();
        let mut session = Self {
            screen,
            machine,
            desktop,
            terminal: Terminal::new(columns, rows),
            editor: LineEditor::new(),
            decoder: Decoder::new(shell.keyboard_layout()),
            shell,
            mirror,
            last_key_ms: timer::uptime_ms(),
            next_refresh_ms: 0,
            cursor_shown: true,
        };
        let (shell, mut out) = session.shell_and_output();
        shell.greet(&mut out);
        shell.prompt(&mut out);
        session.show_input();
        session.repaint();
        session.screen.fade_from(&old, FADE_MS);
        session
    }

    pub fn run(mut self) -> ! {
        loop {
            while let Some(key) = self.next_key() {
                self.on_key(key);
            }
            self.refresh();
            arch::wait_for_interrupt(keyboard::has_input);
        }
    }

    fn next_key(&mut self) -> Option<Key> {
        self.decoder
            .next_key(core::iter::from_fn(keyboard::next_scancode))
    }

    fn shell_and_output(&mut self) -> (&mut Shell, Printer<'_>) {
        let printer = Printer {
            terminal: &mut self.terminal,
            mirror: self.mirror,
        };
        (&mut self.shell, printer)
    }

    fn on_key(&mut self, key: Key) {
        self.last_key_ms = timer::uptime_ms();
        match key {
            Key::PageUp => self.terminal.page_up(),
            Key::PageDown => self.terminal.page_down(),
            Key::Control('l') => self.terminal.clear(),
            Key::Tab => {
                if self.editor.is_cursor_at_end()
                    && let Some(line) = self.shell.complete(&self.editor.text())
                {
                    self.editor.set_text(&line);
                    self.show_input();
                }
            }
            key => match self.editor.handle(key) {
                LineEvent::Ignored => return,
                LineEvent::Edited => self.show_input(),
                LineEvent::Submitted(line) => self.submit(&line),
                LineEvent::Cancelled => {
                    self.shell.cancel(&self.machine);
                    self.terminal.commit_input();
                    let (shell, mut out) = self.shell_and_output();
                    shell.prompt(&mut out);
                    self.show_input();
                }
            },
        }
        self.draw_terminal();
    }

    fn submit(&mut self, line: &str) {
        self.terminal.commit_input();
        if self.mirror {
            serial::write(format_args!("{line}\n"));
        }
        let mut out = Printer {
            terminal: &mut self.terminal,
            mirror: self.mirror,
        };
        let effect = self.shell.execute(line, &self.machine, &mut out);
        match effect {
            Effect::None => {}
            Effect::ClearScreen => self.terminal.clear(),
            Effect::UseDarkTheme => self.set_theme(ThemeKind::Dark),
            Effect::UseLightTheme => self.set_theme(ThemeKind::Light),
            Effect::UseLayout(layout) => self.decoder.set_layout(layout),
            Effect::ShutDown => self.shut_down(),
            Effect::Restart => {
                self.show_farewell("Restarting");
                log!("power", "restarting");
                power::restart()
            }
        }
        let (shell, mut out) = self.shell_and_output();
        shell.prompt(&mut out);
        self.show_input();
        // Commands can change files, memory and services: show it right away.
        self.next_refresh_ms = 0;
    }

    fn show_input(&mut self) {
        self.terminal
            .set_input(&self.editor.text(), self.editor.cursor());
    }

    fn set_theme(&mut self, theme: ThemeKind) {
        if self.desktop.theme() == theme {
            return;
        }
        let old = self.screen.snapshot();
        let (width, height) = self.screen.size();
        self.desktop.set_theme(theme, width, height);
        self.repaint();
        self.screen.fade_from(&old, FADE_MS);
        log!("ui", "{} theme", theme.name());
    }

    fn shut_down(&mut self) -> ! {
        self.show_farewell("Turning off");
        log!("power", "turning off");
        power::shut_down();
        // Still here: this machine has no soft-off that CLOS understands.
        self.show_farewell("It is now safe to turn off this computer");
        log!("power", "soft-off is not available, halted instead");
        arch::halt_forever()
    }

    fn show_farewell(&mut self, message: &str) {
        let old = self.screen.snapshot();
        let theme = self.desktop.theme().theme();
        let mut canvas = self.screen.canvas();
        Splash::prepare(&mut canvas, theme);
        let splash = Splash {
            elapsed_ms: u64::MAX,
            done: 0,
            steps: 1,
            message,
        };
        splash.draw(&mut canvas, theme);
        self.screen.fade_from(&old, FADE_MS);
    }

    /// Periodic work: cursor, clock and meters.
    fn refresh(&mut self) {
        let now = timer::uptime_ms();
        if now >= self.next_refresh_ms {
            self.next_refresh_ms = now + REFRESH_MS;
            let view = self.view();
            let Self {
                screen, desktop, ..
            } = self;
            let mut damage = [None; 3];
            let mut count = 0;
            desktop.update_system(&mut screen.canvas(), &view, |rect| {
                damage[count] = Some(rect);
                count += 1;
            });
            for rect in damage.into_iter().flatten() {
                screen.present(rect);
            }
        }
        if self.cursor_is_on() != self.cursor_shown {
            self.draw_terminal();
        }
    }

    fn cursor_is_on(&self) -> bool {
        // Solid right after a key press, blinking while idle.
        ((timer::uptime_ms() - self.last_key_ms) / BLINK_MS).is_multiple_of(2)
    }

    fn draw_terminal(&mut self) {
        let cursor_on = self.cursor_is_on();
        self.cursor_shown = cursor_on;
        let damage =
            self.desktop
                .update_terminal(&mut self.screen.canvas(), &self.terminal, cursor_on);
        self.screen.present(damage);
    }

    fn repaint(&mut self) {
        let view = self.view();
        self.desktop
            .draw(&mut self.screen.canvas(), &self.terminal, &view);
    }

    fn view(&self) -> SystemView {
        let info = self.machine.info();
        let memory = self.machine.memory();
        SystemView {
            clock: match self.machine.unix_time().map(DateTime::from_unix) {
                Some(now) => format!("{}  {:02}:{:02} UTC", now.date(), now.hour, now.minute),
                None => String::from("CLOS"),
            },
            uptime: duration(self.machine.uptime_ms()),
            facts: [
                ("Kernel", format!("CLOS {}", info.version)),
                ("CPU", info.cpu.clone()),
                (
                    "Machine",
                    String::from(info.hypervisor.unwrap_or("no hypervisor")),
                ),
                ("Firmware", String::from(info.firmware)),
                ("Bootloader", info.bootloader.clone()),
                ("Display", info.display.clone()),
            ]
            .into(),
            memory: memory.physical,
            heap: memory.heap,
            services: self.shell.services(),
        }
    }
}
