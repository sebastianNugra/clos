//! The interactive session: turns key presses into commands and keeps the
//! desktop up to date.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};

use clos_abi::Error;
use clos_core::appearance::Appearance;
use clos_core::credentials::{Credentials, Secret};
use clos_core::format::{DateTime, duration};
use clos_core::grants::{Credential, PORT};
use clos_core::input::Key;
use clos_core::keyboard::Decoder;
use clos_core::line::{LineEditor, LineEvent};
use clos_core::program::{Ending, Launch};
use clos_core::security::Capability;
use clos_core::shell::{Effect, Shell};
use clos_core::syscall::{Next, Services};
use clos_core::system::System;
use clos_core::terminal::{Output, Style, Terminal};
use clos_net::NetError;
use clos_ui::desktop::{Desktop, SystemView};
use clos_ui::splash::Splash;

use crate::arch::user::Stop;
use crate::arch::{self, power, timer};
use crate::display::Screen;
use crate::drivers::keyboard;
use crate::log;
use crate::machine::Machine;
use crate::memory::frames;
use crate::network::{self, Link};
use crate::process::Process;
use crate::random;
use crate::serial;

const BLINK_MS: u64 = 530;
const REFRESH_MS: u64 = 1000;
const FADE_MS: u64 = 350;
/// Time between updates of the screen while a program runs.
const FRAME_MS: u64 = 50;
/// Most key presses that are kept while a program runs.
const MAX_TYPED_AHEAD: usize = 256;

pub struct Session {
    screen: Screen,
    machine: Machine,
    desktop: Desktop,
    terminal: Terminal,
    editor: LineEditor,
    shell: Shell,
    decoder: Decoder,
    /// Keys pressed while a program was running.
    typed_ahead: VecDeque<Key>,
    /// Copies the terminal to the serial log, for automated tests.
    mirror: bool,
    network: Option<Link>,
    credentials: Credentials,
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

/// What the session needs besides the screen, the machine and the shell.
pub struct Options {
    /// Copies the terminal to the serial log, for automated tests.
    pub mirror: bool,
    pub network: Option<Link>,
    pub credentials: Credentials,
}

/// A line that a program asked for.
struct Question {
    editor: LineEditor,
    /// Whether a program is waiting for the line, and whether it is a secret.
    asked: Option<bool>,
}

/// Longest line that can be typed for a program, in characters.
const MAX_ANSWER: usize = clos_abi::MAX_LINE / 4;

/// What a running program gets from the rest of the system.
struct ProgramServices<'a> {
    name: &'a str,
    shell: &'a mut Shell,
    machine: &'a Machine,
    network: Option<&'a mut Link>,
    credentials: &'a Credentials,
    question: &'a mut Question,
    keys: &'a mut VecDeque<Key>,
    out: Printer<'a>,
}

impl ProgramServices<'_> {
    fn show_answer(&mut self, hidden: bool) {
        let editor = &self.question.editor;
        let mut text = editor.text();
        if hidden {
            text = text.chars().map(|_| '•').collect();
        }
        self.out.terminal.set_input(&text, editor.cursor());
    }
}

impl Services for ProgramServices<'_> {
    fn print(&mut self, text: &str) {
        self.out.write(Style::Text, text);
    }

    fn uptime_ms(&self) -> u64 {
        self.machine.uptime_ms()
    }

    fn version(&self) -> &str {
        self.machine.info().version
    }

    fn random(&mut self, buffer: &mut [u8]) -> Result<(), Error> {
        random::fill(buffer).map_err(|_| Error::NotAvailable)
    }

    fn unix_time(&self) -> Option<u64> {
        self.machine.unix_time()?.try_into().ok()
    }

    fn columns(&self) -> usize {
        self.out.terminal.columns()
    }

    fn credential(&self, which: Credential) -> Option<&[u8]> {
        self.credentials.get(which).map(Secret::as_bytes)
    }

    fn read_line(&mut self, hidden: bool) -> Option<String> {
        if self.question.asked != Some(hidden) {
            self.question.asked = Some(hidden);
            self.show_answer(hidden);
        }
        while let Some(key) = self.keys.pop_front() {
            match key {
                Key::PageUp => self.out.terminal.page_up(),
                Key::PageDown => self.out.terminal.page_down(),
                key => match self.question.editor.handle(key) {
                    LineEvent::Submitted(line) => {
                        self.out.terminal.commit_input();
                        self.question.asked = None;
                        if hidden {
                            // Secrets do not belong in the history.
                            self.question.editor = LineEditor::with_limit(MAX_ANSWER);
                        } else if self.out.mirror {
                            serial::write(format_args!("{line}\n"));
                        }
                        return Some(line);
                    }
                    LineEvent::Ignored => {}
                    LineEvent::Edited | LineEvent::Cancelled => self.show_answer(hidden),
                },
            }
        }
        None
    }

    fn connect(&mut self, host: &str) -> Option<Result<(), Error>> {
        let Some(network) = self.network.as_mut() else {
            return Some(Err(Error::NotAvailable));
        };
        let result = network.connect(host, PORT, timer::uptime_ms())?;
        match &result {
            Ok(()) => {
                self.shell.program_connected(self.name, host, self.machine);
                log!("net", "{} connected to {host}", self.name);
            }
            Err(error) => log!("net", "{} could not reach {host}: {error}", self.name),
        }
        Some(result.map_err(network_error))
    }

    fn send(&mut self, data: &[u8]) -> Option<Result<usize, Error>> {
        let Some(network) = self.network.as_mut() else {
            return Some(Err(Error::NotAvailable));
        };
        network.expect_answer(timer::uptime_ms());
        Some(network.send(data)?.map_err(network_error))
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Option<Result<usize, Error>> {
        let Some(network) = self.network.as_mut() else {
            return Some(Err(Error::NotAvailable));
        };
        let result = network.receive(buffer, timer::uptime_ms())?;
        Some(result.map_err(network_error))
    }

    fn disconnect(&mut self) {
        if let Some(network) = self.network.as_mut() {
            network.close();
        }
    }

    fn report_denial(&mut self, capability: Capability) {
        self.shell
            .program_denied(self.name, capability, self.machine);
        log!("process", "{}: denied: {}", self.name, capability.name());
    }
}

fn network_error(error: NetError) -> Error {
    match error {
        NetError::NoAddress => Error::NotAvailable,
        NetError::UnknownHost => Error::UnknownHost,
        NetError::Forbidden => Error::Denied,
        NetError::Refused => Error::Refused,
        NetError::TimedOut => Error::TimedOut,
        NetError::NotConnected => Error::NotConnected,
    }
}

impl Session {
    /// Prepares the desktop and fades it in over what is on screen.
    pub fn start(screen: Screen, machine: Machine, shell: Shell, options: Options) -> Self {
        let (width, height) = screen.size();
        let desktop = Desktop::new(width, height, shell.appearance());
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
            typed_ahead: VecDeque::new(),
            shell,
            mirror: options.mirror,
            network: options.network,
            credentials: options.credentials,
            last_key_ms: timer::uptime_ms(),
            next_refresh_ms: 0,
            cursor_shown: true,
        };
        session.update_network_info();
        let (shell, mut out) = session.shell_and_output();
        shell.greet(&mut out);
        shell.prompt(&mut out);
        session.show_input();
        session.repaint();
        session.screen.fade_from(&old, FADE_MS);
        session
    }

    /// Handles commands for as long as the machine runs, starting with one that
    /// was chosen before the start, if there is any.
    pub fn run(mut self, first_command: Option<&str>) -> ! {
        if let Some(command) = first_command {
            self.terminal.set_input(command, command.chars().count());
            self.submit(command);
        }
        loop {
            self.poll_network();
            while let Some(key) = self.typed_ahead.pop_front().or_else(|| self.next_key()) {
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
            Effect::UseAppearance(look) => self.set_appearance(look),
            Effect::UseLayout(layout) => self.decoder.set_layout(layout),
            Effect::Run(launch) => self.run_program(&launch),
            Effect::Lookup(name) => self.look_up(&name),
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

    fn poll_network(&mut self) {
        if let Some(network) = &mut self.network
            && network.poll(timer::uptime_ms())
        {
            self.update_network_info();
        }
    }

    fn update_network_info(&mut self) {
        let info = self.network.as_ref().map(network::describe);
        if let Some(address) = info.as_ref().and_then(|info| info.address.as_ref()) {
            log!("net", "address {address}");
        }
        self.machine.set_network(info);
        self.next_refresh_ms = 0;
    }

    /// Asks for the addresses of a server and waits for the answer.
    fn look_up(&mut self, name: &str) {
        let result = loop {
            self.poll_network();
            let Some(network) = &mut self.network else {
                break Err(String::from("there is no network card that CLOS knows"));
            };
            if let Some(result) = network.lookup(name, timer::uptime_ms()) {
                break result.map_err(|error| error.to_string());
            }
            if self.stop_requested() {
                if let Some(network) = &mut self.network {
                    network.cancel_lookup();
                }
                break Err(String::from("it was stopped"));
            }
            self.refresh();
            arch::wait_for_interrupt(keyboard::has_input);
        };
        let (shell, mut out) = self.shell_and_output();
        shell.lookup_ended(result, &mut out);
    }

    fn run_program(&mut self, launch: &Launch) {
        let ending = self.run_until_it_ends(launch);
        let mut out = Printer {
            terminal: &mut self.terminal,
            mirror: self.mirror,
        };
        if !out.terminal.is_at_line_start() {
            out.write(Style::Text, "\n");
        }
        self.shell
            .program_ended(&launch.name, ending, &self.machine, &mut out);
    }

    /// Alternates between the program and everything that must go on meanwhile:
    /// the screen, the clock and the key that stops it.
    fn run_until_it_ends(&mut self, launch: &Launch) -> Result<Ending, String> {
        let name = launch.name.as_str();
        let mut process = Process::load(launch).map_err(|error| {
            log!("process", "{name} was not started: {error}");
            error.to_string()
        })?;
        log!("process", "{name} started, {} pages", process.frame_count());
        let mut next_frame_ms = 0;
        let mut question = Question {
            editor: LineEditor::with_limit(MAX_ANSWER),
            asked: None,
        };
        // A system call whose answer takes time.
        let mut unanswered = None;
        let ending = loop {
            if self.stop_requested() {
                break Ending::Stopped;
            }
            let now = timer::uptime_ms();
            if now >= next_frame_ms {
                next_frame_ms = now + FRAME_MS;
                self.refresh();
                self.draw_terminal();
            }
            self.poll_network();
            let stop = match unanswered.take() {
                Some(request) => Stop::Call(request),
                None => process.run(),
            };
            match stop {
                Stop::Interrupt => {}
                Stop::Call(request) => {
                    let mut services = ProgramServices {
                        name,
                        shell: &mut self.shell,
                        machine: &self.machine,
                        network: self.network.as_mut(),
                        credentials: &self.credentials,
                        question: &mut question,
                        keys: &mut self.typed_ahead,
                        out: Printer {
                            terminal: &mut self.terminal,
                            mirror: self.mirror,
                        },
                    };
                    match process.answer(request, &mut services) {
                        Next::Continue(_) => {}
                        Next::Exit(code) => break Ending::Exited(code),
                        Next::Wait => {
                            unanswered = Some(request);
                            arch::wait_for_interrupt(keyboard::has_input);
                        }
                    }
                }
                Stop::Fault(fault) => {
                    log!(
                        "process",
                        "{name}: {} (vector {}) error={:#x} address={:#x} rip={:#x}",
                        fault.name,
                        fault.vector,
                        fault.error_code,
                        fault.address.unwrap_or(0),
                        fault.instruction
                    );
                    break Ending::Crashed(fault);
                }
            }
        };
        drop(process);
        if let Some(network) = &mut self.network {
            network.close();
        }
        if question.asked.is_some() {
            self.terminal.commit_input();
        }
        let memory = frames::stats();
        log!(
            "process",
            "{name} ended, {} pages in use",
            (memory.managed - memory.available) / frames::FRAME_SIZE
        );
        Ok(ending)
    }

    /// Whether Ctrl+C was pressed. Other keys are kept for the shell.
    fn stop_requested(&mut self) -> bool {
        while let Some(key) = self.next_key() {
            if key == Key::Control('c') {
                self.typed_ahead.clear();
                return true;
            }
            self.last_key_ms = timer::uptime_ms();
            if self.typed_ahead.len() < MAX_TYPED_AHEAD {
                self.typed_ahead.push_back(key);
            }
        }
        false
    }

    fn show_input(&mut self) {
        self.terminal
            .set_input(&self.editor.text(), self.editor.cursor());
    }

    fn set_appearance(&mut self, look: Appearance) {
        if self.desktop.appearance() == look {
            return;
        }
        let old = self.screen.snapshot();
        let (width, height) = self.screen.size();
        self.desktop.set_appearance(look, width, height);
        self.repaint();
        self.screen.fade_from(&old, FADE_MS);
        log!(
            "ui",
            "{} {} theme, {} wallpaper",
            look.palette.name,
            look.mode.name(),
            look.pattern.name()
        );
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
        let theme = &self.desktop.theme().clone();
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
            services: self.shell.services(&self.machine),
        }
    }
}
