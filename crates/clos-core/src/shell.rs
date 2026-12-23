//! The CLOS shell: parses command lines and runs built-in commands.
//!
//! Every command is an entry of [`COMMANDS`], which is also what `help` prints,
//! so there cannot be a listed command that does not exist. Commands never
//! touch hardware: whatever needs the kernel is returned as an [`Effect`].

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::net::Ipv4Addr;

use crate::appearance::{Appearance, COLORS, PALETTES, Pattern};
use crate::assistant::{Assistant, Cancel, KeywordProvider, Refusal, State, TOOLS, ToolId};
use crate::files::PROGRAMS;
use crate::format::{DateTime, duration, size};
use crate::grants::is_host_name;
use crate::keyboard::Layout;
use crate::program::{Ending, Launch};
use crate::security::{AuditLog, Capability, Decision, Outcome, Subject, decide};
use crate::system::{Service, ServiceState, System};
use crate::terminal::{Output, Style};
use crate::vfs::{FileSystem, FsError, NodeKind, Path};

/// Something the kernel has to do after a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    ClearScreen,
    UseAppearance(Appearance),
    UseLayout(Layout),
    /// Afterwards, the kernel calls [`Shell::program_ended`].
    Run(Launch),
    /// Find the addresses of this name and call [`Shell::lookup_ended`].
    Lookup(String),
    ShutDown,
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PowerAction {
    ShutDown,
    Restart,
}

impl PowerAction {
    const fn name(self) -> &'static str {
        match self {
            PowerAction::ShutDown => "shutdown",
            PowerAction::Restart => "reboot",
        }
    }
}

/// Why a command failed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Failure {
    Usage,
    File(String, FsError),
    Denied(Capability),
    Message(String),
}

type CommandResult = Result<Effect, Failure>;

struct Command {
    name: &'static str,
    usage: &'static str,
    summary: &'static str,
    capability: Capability,
    run: fn(&mut Shell, &[String], &dyn System, &mut dyn Output) -> CommandResult,
}

macro_rules! commands {
    ($($name:literal, $usage:literal, $summary:literal, $capability:ident => $run:expr;)*) => {
        &[$(Command {
            name: $name,
            usage: $usage,
            summary: $summary,
            capability: Capability::$capability,
            run: $run,
        }),*]
    };
}

static COMMANDS: &[Command] = commands! {
    "help", "help [command]", "List the commands or explain one", ReadSystemInfo => Shell::help;
    "about", "about", "What CLOS is", ReadSystemInfo => Shell::about;
    "version", "version", "Show the version", ReadSystemInfo => Shell::version;
    "info", "info", "Describe this machine", ReadSystemInfo => Shell::info;
    "memory", "memory", "Show memory usage", ReadSystemInfo => Shell::memory;
    "uptime", "uptime", "Show the time since boot", ReadSystemInfo => Shell::uptime;
    "date", "date", "Show the date and time in UTC", ReadSystemInfo => Shell::date;
    "services", "services", "List the system services", ReadSystemInfo => Shell::list_services;
    "net", "net", "Show the state of the network", ReadSystemInfo => Shell::net;
    "lookup", "lookup <name>", "Find the address of a server", UseNetwork => Shell::lookup;
    "audit", "audit", "Show recent security events", ReadSystemInfo => Shell::show_audit;
    "ls", "ls [path]", "List a directory", ReadFiles => Shell::ls;
    "cd", "cd [path]", "Change the current directory", ReadFiles => Shell::cd;
    "pwd", "pwd", "Show the current directory", ReadFiles => Shell::pwd;
    "cat", "cat <file>", "Show a text file", ReadFiles => Shell::cat;
    "write", "write <file> <text>", "Create or replace a file", WriteFiles => Shell::write;
    "append", "append <file> <text>", "Add a line to a file", WriteFiles => Shell::append;
    "mkdir", "mkdir <path>", "Create a directory", WriteFiles => Shell::mkdir;
    "rm", "rm <path>", "Remove a file or an empty directory", WriteFiles => Shell::rm;
    "run", "run <program> [text]", "Run a program in user mode", RunPrograms => Shell::run;
    "echo", "echo [text]", "Print text", UseTerminal => Shell::echo;
    "clear", "clear", "Clear the terminal", ChangePreferences => Shell::clear;
    "theme", "theme [names]", "Show or change the colors", ChangePreferences => Shell::theme;
    "accent", "accent <color>", "Change the highlight color", ChangePreferences => Shell::accent;
    "wallpaper", "wallpaper [options]", "Show or change the background", ChangePreferences => Shell::wallpaper;
    "keyboard", "keyboard [us|latam]", "Show or change the keyboard layout", ChangePreferences => Shell::keyboard;
    "ai", "ai [on|off|lock]", "Control the assistant interface", ControlAssistant => Shell::ai;
    "ask", "ask <request>", "Send a request to the assistant", ControlAssistant => Shell::ask;
    "reboot", "reboot", "Restart the machine", ControlPower => Shell::reboot;
    "shutdown", "shutdown", "Turn the machine off", ControlPower => Shell::shutdown;
};

pub struct Shell {
    storage: Box<dyn FileSystem>,
    directory: Path,
    audit: AuditLog,
    assistant: Assistant,
    layout: Layout,
    appearance: Appearance,
    /// Operation that waits for the operator's confirmation.
    pending: Option<PowerAction>,
}

impl Shell {
    pub fn new(storage: Box<dyn FileSystem>, layout: Layout, appearance: Appearance) -> Self {
        Self {
            storage,
            directory: Path::root(),
            audit: AuditLog::new(),
            assistant: Assistant::new(Box::new(KeywordProvider)),
            layout,
            appearance,
            pending: None,
        }
    }

    pub fn keyboard_layout(&self) -> Layout {
        self.layout
    }

    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    pub fn greet(&self, out: &mut dyn Output) {
        out.write(Style::Strong, "Welcome to CLOS. ");
        out.write(Style::Text, "Type ");
        out.write(Style::Accent, "help");
        out.line(Style::Text, " to see what it can do.");
        out.line(Style::Text, "");
    }

    pub fn prompt(&self, out: &mut dyn Output) {
        if self.pending.is_some() {
            out.write(Style::Warning, "Type yes to confirm: ");
        } else {
            out.write(Style::Dim, &format!("{} ", self.directory));
            out.write(Style::Accent, "> ");
        }
    }

    /// Runs one line of input.
    pub fn execute(&mut self, line: &str, system: &dyn System, out: &mut dyn Output) -> Effect {
        if let Some(action) = self.pending.take() {
            return self.answer(action, line, system, out);
        }
        let words = match split_words(line) {
            Ok(words) => words,
            Err(UnclosedQuote) => {
                out.line(Style::Error, "A quote is missing its closing pair.");
                return Effect::None;
            }
        };
        let Some((name, arguments)) = words.split_first() else {
            return Effect::None;
        };
        // The programs of the ISO can be started by their name alone.
        let as_program: Vec<String>;
        let (command, arguments) = match find_command(name) {
            Some(command) => (Some(command), arguments),
            None if self.is_program(name) => {
                as_program = words.clone();
                (find_command("run"), as_program.as_slice())
            }
            None => (None, arguments),
        };
        let Some(command) = command else {
            out.write(Style::Error, &format!("Unknown command: {name}. "));
            out.line(Style::Text, "Type help to see the list.");
            return Effect::None;
        };
        let result = self
            .authorize(command)
            .and_then(|()| (command.run)(self, arguments, system, out));
        match result {
            Ok(effect) => return effect,
            Err(Failure::Usage) => {
                out.line(Style::Error, &format!("Usage: {}", command.usage));
            }
            Err(Failure::File(path, error)) => {
                out.line(Style::Error, &format!("{path}: {error}"));
            }
            Err(Failure::Denied(capability)) => {
                let detail = format!("{name}: {}", capability.name());
                self.audit.record(
                    system.uptime_ms(),
                    Subject::Operator,
                    Outcome::Denied,
                    &detail,
                );
                out.line(Style::Error, "The security policy does not allow this.");
            }
            Err(Failure::Message(message)) => out.line(Style::Error, &message),
        }
        Effect::None
    }

    fn is_program(&self, name: &str) -> bool {
        programs()
            .and_then(|programs| programs.resolve(name))
            .ok()
            .filter(|path| !name.contains('/') && path.split_last().is_some())
            .and_then(|path| self.storage.metadata(&path).ok())
            .is_some_and(|metadata| metadata.kind == NodeKind::File)
    }

    /// Drops an operation that waits for confirmation, if there is one.
    pub fn cancel(&mut self, system: &dyn System) {
        if let Some(action) = self.pending.take() {
            self.record(system, Outcome::Declined, action.name());
        }
    }

    /// Completes the last word of `line`, or returns `None` if it cannot.
    pub fn complete(&self, line: &str) -> Option<String> {
        if self.pending.is_some() {
            return None;
        }
        let start = line.rfind(' ').map_or(0, |space| space + 1);
        let (before, word) = line.split_at(start);
        if before.trim().is_empty() {
            let names = COMMANDS
                .iter()
                .map(|command| (command.name.to_string(), ' '));
            return Some(format!("{before}{}", complete_from(word, names)?));
        }
        let name_start = word.rfind('/').map_or(0, |slash| slash + 1);
        let (parent, name) = word.split_at(name_start);
        let base = if before.trim() == "run" {
            &programs().ok()?
        } else {
            &self.directory
        };
        let directory = base.resolve(parent).ok()?;
        let entries = self
            .storage
            .list(&directory)
            .ok()?
            .into_iter()
            .map(|entry| {
                let is_directory = entry.metadata.kind == NodeKind::Directory;
                (entry.name, if is_directory { '/' } else { ' ' })
            });
        Some(format!("{before}{parent}{}", complete_from(name, entries)?))
    }

    /// Parts of the system and whether they really exist.
    pub fn services(&self, system: &dyn System) -> Vec<Service> {
        use ServiceState::{Off, Planned, Running};
        let assistant = match self.assistant.state() {
            State::On => Running,
            State::Off | State::Locked => Off,
        };
        let network = match system.network() {
            Some(info) if info.address.is_some() => Running,
            _ => Off,
        };
        [
            ("Event dispatcher", "timer and keyboard events", Running),
            ("Storage", "in-memory files, lost on restart", Running),
            ("Permissions", "fixed policy and audit log", Running),
            ("System information", "CPU, memory and boot data", Running),
            ("Offline assistant", "keywords only, no AI model", assistant),
            ("Programs", "in user mode, one at a time", Running),
            ("Scheduler", "needs the APIC timer", Planned),
            ("Network", "outgoing connections only", network),
        ]
        .into_iter()
        .map(|(name, detail, state)| Service {
            name,
            detail,
            state,
        })
        .collect()
    }

    /// Applies the policy to the operator. Operations that need confirmation
    /// pass here and ask for it themselves.
    fn authorize(&self, command: &Command) -> Result<(), Failure> {
        match decide(Subject::Operator, command.capability) {
            Decision::Allow | Decision::Confirm => Ok(()),
            Decision::Deny => Err(Failure::Denied(command.capability)),
        }
    }

    fn record(&mut self, system: &dyn System, outcome: Outcome, detail: &str) {
        self.audit
            .record(system.uptime_ms(), Subject::Operator, outcome, detail);
    }

    fn resolve(&self, input: &str) -> Result<Path, Failure> {
        self.directory
            .resolve(input)
            .map_err(|error| Failure::File(input.to_string(), error))
    }

    // Commands about the system.

    fn help(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        match args {
            [] => {
                for command in COMMANDS {
                    out.write(Style::Accent, &format!("  {:<22}", command.usage));
                    out.line(Style::Text, command.summary);
                }
                out.line(Style::Text, "");
                out.line(
                    Style::Dim,
                    "Tab completes, Up and Down browse the history, Ctrl+C discards the line.",
                );
                Ok(Effect::None)
            }
            [name] => {
                let command = find_command(name)
                    .ok_or_else(|| Failure::Message(format!("Unknown command: {name}.")))?;
                out.write(Style::Accent, command.usage);
                out.line(Style::Text, &format!(": {}.", command.summary));
                Ok(Effect::None)
            }
            _ => Err(Failure::Usage),
        }
    }

    fn about(
        &mut self,
        args: &[String],
        system: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        no_arguments(args)?;
        out.line(Style::Strong, &format!("CLOS {}", system.info().version));
        for line in [
            "An experimental operating system for x86_64 with its own kernel,",
            "written in Rust. It boots on bare metal through Limine and does",
            "not contain or need Linux.",
            "",
            "Programs run in user mode, isolated from the kernel, one at a time.",
            "The shell and the desktop are still part of the kernel. There is no",
            "network and no permanent storage yet. The services command shows the",
            "state of each part.",
        ] {
            out.line(Style::Text, line);
        }
        Ok(Effect::None)
    }

    fn version(
        &mut self,
        args: &[String],
        system: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        no_arguments(args)?;
        out.line(Style::Text, &format!("CLOS {}", system.info().version));
        Ok(Effect::None)
    }

    fn info(
        &mut self,
        args: &[String],
        system: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        no_arguments(args)?;
        let info = system.info();
        let usage = self.storage.usage();
        let kept = if self.storage.is_persistent() {
            "permanent"
        } else {
            "lost on restart"
        };
        let storage = format!(
            "{}, {} of {}, {kept}",
            self.storage.name(),
            size(usage.used as u64),
            size(usage.capacity as u64),
        );
        let keyboard = match info.keyboard {
            Some(kind) => format!("{kind}, {} layout", self.layout.description()),
            None => "not found".to_string(),
        };
        for (label, value) in [
            ("Kernel", format!("CLOS {}, x86_64", info.version)),
            ("CPU", info.cpu.clone()),
            (
                "Machine",
                info.hypervisor
                    .unwrap_or("no hypervisor detected")
                    .to_string(),
            ),
            ("Firmware", info.firmware.to_string()),
            ("Bootloader", info.bootloader.clone()),
            ("Display", info.display.clone()),
            ("Keyboard", keyboard),
            ("Memory", size(system.memory().physical.total)),
            ("Storage", storage),
        ] {
            field(out, label, &value);
        }
        Ok(Effect::None)
    }

    fn memory(
        &mut self,
        args: &[String],
        system: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        no_arguments(args)?;
        let memory = system.memory();
        for (label, meter) in [("Physical", memory.physical), ("Kernel heap", memory.heap)] {
            let value = format!(
                "{} used, {} free, {} in total",
                size(meter.used),
                size(meter.free()),
                size(meter.total)
            );
            field(out, label, &value);
        }
        out.line(Style::Text, "");
        out.line(Style::Dim, "Address ranges at boot");
        for (kind, bytes) in &memory.regions {
            field(out, kind, &size(*bytes));
        }
        Ok(Effect::None)
    }

    fn uptime(
        &mut self,
        args: &[String],
        system: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        no_arguments(args)?;
        out.line(Style::Text, &duration(system.uptime_ms()));
        Ok(Effect::None)
    }

    fn date(
        &mut self,
        args: &[String],
        system: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        no_arguments(args)?;
        let now = system
            .unix_time()
            .ok_or_else(|| Failure::Message("This machine has no clock.".to_string()))?;
        let now = DateTime::from_unix(now);
        out.line(Style::Text, &format!("{} {} UTC", now.date(), now.time()));
        Ok(Effect::None)
    }

    fn list_services(
        &mut self,
        args: &[String],
        system: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        no_arguments(args)?;
        for service in self.services(system) {
            let style = match service.state {
                ServiceState::Running => Style::Accent,
                ServiceState::Off => Style::Warning,
                ServiceState::Planned => Style::Dim,
            };
            out.write(style, &format!("  {:<9}", service.state.name()));
            out.write(Style::Text, &format!("{:<22}", service.name));
            out.line(Style::Dim, service.detail);
        }
        Ok(Effect::None)
    }

    fn show_audit(
        &mut self,
        args: &[String],
        _: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        const SHOWN: usize = 15;
        no_arguments(args)?;
        let total = self.audit.total();
        if total == 0 {
            out.line(Style::Text, "No security events yet.");
            return Ok(Effect::None);
        }
        let skip = self.audit.events().len().saturating_sub(SHOWN);
        for event in self.audit.events().skip(skip) {
            let style = match event.outcome {
                Outcome::Allowed | Outcome::Confirmed => Style::Accent,
                Outcome::Declined | Outcome::Rejected => Style::Warning,
                Outcome::Denied | Outcome::Stopped => Style::Error,
            };
            let seconds = event.uptime_ms / 1000;
            out.write(
                Style::Dim,
                &format!("  #{:<4}{seconds:>5} s  ", event.sequence),
            );
            out.write(style, &format!("{:<10}", event.outcome.name()));
            out.line(
                Style::Text,
                &format!("{:<10}{}", event.subject.name(), event.detail),
            );
        }
        Ok(Effect::None)
    }

    fn net(&mut self, args: &[String], system: &dyn System, out: &mut dyn Output) -> CommandResult {
        no_arguments(args)?;
        let network = system
            .network()
            .ok_or_else(|| Failure::Message("There is no network card that CLOS knows.".into()))?;
        field(out, "Card", network.card);
        field(out, "Hardware address", &network.hardware_address);
        for (label, value) in [
            ("Address", &network.address),
            ("Gateway", &network.gateway),
            ("Name server", &network.name_server),
        ] {
            field(out, label, value.as_deref().unwrap_or("none yet"));
        }
        Ok(Effect::None)
    }

    fn lookup(&mut self, args: &[String], _: &dyn System, _: &mut dyn Output) -> CommandResult {
        let [name] = args else {
            return Err(Failure::Usage);
        };
        if !is_host_name(name) {
            let message =
                format!("{name} is not the name of a server. Example: lookup example.com");
            return Err(Failure::Message(message));
        }
        Ok(Effect::Lookup(name.to_ascii_lowercase()))
    }

    /// Shows what a lookup found, or why it found nothing.
    pub fn lookup_ended(&self, result: Result<Vec<Ipv4Addr>, String>, out: &mut dyn Output) {
        match result {
            Ok(addresses) => {
                for address in addresses {
                    out.line(Style::Text, &address.to_string());
                }
            }
            Err(problem) => out.line(Style::Error, &format!("It did not work: {problem}.")),
        }
    }

    /// Writes down that a program connected to a server.
    pub fn program_connected(&mut self, name: &str, host: &str, system: &dyn System) {
        self.audit.record(
            system.uptime_ms(),
            Subject::Program,
            Outcome::Allowed,
            &format!("{name}: connect to {host}"),
        );
    }

    // Commands about files.

    fn ls(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        let input = match args {
            [] => "",
            [path] => path.as_str(),
            _ => return Err(Failure::Usage),
        };
        let path = self.resolve(input)?;
        let entries = self.storage.list(&path).map_err(|error| on(&path, error))?;
        if entries.is_empty() {
            out.line(Style::Dim, "(empty)");
        }
        for entry in entries {
            let (style, name, amount) = match entry.metadata.kind {
                NodeKind::Directory => {
                    let count = entry.metadata.size;
                    let unit = if count == 1 { "entry" } else { "entries" };
                    (
                        Style::Accent,
                        format!("{}/", entry.name),
                        format!("{count} {unit}"),
                    )
                }
                NodeKind::File => (Style::Text, entry.name, size(entry.metadata.size as u64)),
            };
            out.write(style, &format!("  {name:<24}"));
            let note = if entry.metadata.read_only {
                "  read-only"
            } else {
                ""
            };
            out.line(Style::Dim, &format!("{amount}{note}"));
        }
        Ok(Effect::None)
    }

    fn cd(&mut self, args: &[String], _: &dyn System, _: &mut dyn Output) -> CommandResult {
        let input = match args {
            [] => "/",
            [path] => path.as_str(),
            _ => return Err(Failure::Usage),
        };
        let path = self.resolve(input)?;
        let metadata = self
            .storage
            .metadata(&path)
            .map_err(|error| on(&path, error))?;
        if metadata.kind != NodeKind::Directory {
            return Err(on(&path, FsError::NotADirectory));
        }
        self.directory = path;
        Ok(Effect::None)
    }

    fn pwd(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        no_arguments(args)?;
        out.line(Style::Text, &self.directory.to_string());
        Ok(Effect::None)
    }

    fn cat(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        let [file] = args else {
            return Err(Failure::Usage);
        };
        let path = self.resolve(file)?;
        let data = self.storage.read(&path).map_err(|error| on(&path, error))?;
        let text = String::from_utf8(data)
            .map_err(|_| Failure::Message(format!("{path}: not a text file")))?;
        out.write(Style::Text, &text);
        if !text.is_empty() && !text.ends_with('\n') {
            out.write(Style::Text, "\n");
        }
        Ok(Effect::None)
    }

    fn write(&mut self, args: &[String], system: &dyn System, _: &mut dyn Output) -> CommandResult {
        let (path, text) = self.file_and_text(args)?;
        self.storage
            .write(&path, text.as_bytes())
            .map_err(|error| on(&path, error))?;
        self.record(system, Outcome::Allowed, &format!("write {path}"));
        Ok(Effect::None)
    }

    fn append(
        &mut self,
        args: &[String],
        system: &dyn System,
        _: &mut dyn Output,
    ) -> CommandResult {
        let (path, text) = self.file_and_text(args)?;
        self.storage
            .append(&path, text.as_bytes())
            .map_err(|error| on(&path, error))?;
        self.record(system, Outcome::Allowed, &format!("append {path}"));
        Ok(Effect::None)
    }

    fn file_and_text(&self, args: &[String]) -> Result<(Path, String), Failure> {
        let (file, words) = args.split_first().ok_or(Failure::Usage)?;
        if words.is_empty() {
            return Err(Failure::Usage);
        }
        Ok((self.resolve(file)?, format!("{}\n", words.join(" "))))
    }

    fn mkdir(&mut self, args: &[String], system: &dyn System, _: &mut dyn Output) -> CommandResult {
        let [directory] = args else {
            return Err(Failure::Usage);
        };
        let path = self.resolve(directory)?;
        self.storage
            .create_directory(&path)
            .map_err(|error| on(&path, error))?;
        self.record(system, Outcome::Allowed, &format!("mkdir {path}"));
        Ok(Effect::None)
    }

    fn rm(&mut self, args: &[String], system: &dyn System, _: &mut dyn Output) -> CommandResult {
        let [target] = args else {
            return Err(Failure::Usage);
        };
        let path = self.resolve(target)?;
        if self.directory.starts_with(&path) {
            let message = format!("{path}: you are inside this directory");
            return Err(Failure::Message(message));
        }
        self.storage
            .remove(&path)
            .map_err(|error| on(&path, error))?;
        self.record(system, Outcome::Allowed, &format!("rm {path}"));
        Ok(Effect::None)
    }

    // Programs.

    /// Only programs that came with the ISO can be run, never other files.
    fn run(&mut self, args: &[String], system: &dyn System, _: &mut dyn Output) -> CommandResult {
        let (name, words) = args.split_first().ok_or(Failure::Usage)?;
        let programs = programs().map_err(|error| Failure::File(PROGRAMS.to_string(), error))?;
        let path = if name.contains('/') {
            self.resolve(name)?
        } else {
            programs
                .resolve(name)
                .map_err(|error| Failure::File(name.clone(), error))?
        };
        let name = match path.split_last() {
            Some((parent, name)) if parent == programs.components() => name.to_string(),
            _ => {
                let message = format!("{path}: only the programs in {PROGRAMS} can be run");
                return Err(Failure::Message(message));
            }
        };
        let image = self.storage.read(&path).map_err(|error| on(&path, error))?;
        self.record(system, Outcome::Allowed, &format!("run {name}"));
        Ok(Effect::Run(Launch {
            name,
            image,
            argument: words.join(" "),
        }))
    }

    /// Tells the operator how a program ended. An error means that it could not
    /// even start.
    pub fn program_ended(
        &mut self,
        name: &str,
        ending: Result<Ending, String>,
        system: &dyn System,
        out: &mut dyn Output,
    ) {
        match ending {
            Ok(Ending::Exited(0)) => {}
            Ok(Ending::Exited(code)) => {
                out.line(Style::Dim, &format!("{name} ended with code {code}."));
            }
            Ok(Ending::Stopped) => {
                self.record(system, Outcome::Stopped, name);
                out.line(Style::Warning, &format!("{name} was stopped."));
            }
            Ok(Ending::Crashed(fault)) => {
                let now = system.uptime_ms();
                let mut detail = format!("{name}: {}", fault.name);
                if let Some(address) = fault.address {
                    detail.push_str(&format!(" at {address:#x}"));
                }
                self.audit
                    .record(now, Subject::Program, Outcome::Stopped, &detail);
                out.line(Style::Error, &format!("{name} was stopped: {fault}."));
            }
            Err(problem) => {
                self.record(system, Outcome::Rejected, &format!("run {name}: {problem}"));
                out.line(Style::Error, &format!("{name}: {problem}"));
            }
        }
    }

    /// Records that the policy denied something to a running program.
    pub fn program_denied(&mut self, name: &str, capability: Capability, system: &dyn System) {
        let now = system.uptime_ms();
        let detail = format!("{name}: {}", capability.name());
        self.audit
            .record(now, Subject::Program, Outcome::Denied, &detail);
    }

    // Commands about the terminal.

    fn echo(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        out.line(Style::Text, &args.join(" "));
        Ok(Effect::None)
    }

    fn clear(&mut self, args: &[String], _: &dyn System, _: &mut dyn Output) -> CommandResult {
        no_arguments(args)?;
        Ok(Effect::ClearScreen)
    }

    fn theme(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        if args.is_empty() {
            for palette in PALETTES {
                let current = palette == self.appearance.palette;
                let style = if current { Style::Accent } else { Style::Text };
                out.write(style, &format!("  {:<12}", palette.name));
                let note = if current { " (current)" } else { "" };
                out.line(Style::Dim, &format!("{}{note}", palette.description));
            }
            let mode = self.appearance.mode.name();
            out.line(
                Style::Dim,
                &format!("Each one can be dark or light, now {mode}. Example: theme clay light"),
            );
            return Ok(Effect::None);
        }
        self.appearance
            .set_theme(args.iter().map(String::as_str))
            .map_err(Failure::Message)?;
        Ok(Effect::UseAppearance(self.appearance))
    }

    fn accent(&mut self, args: &[String], _: &dyn System, _: &mut dyn Output) -> CommandResult {
        let [color] = args else {
            return Err(Failure::Usage);
        };
        self.appearance
            .set_accent(color)
            .map_err(Failure::Message)?;
        Ok(Effect::UseAppearance(self.appearance))
    }

    fn wallpaper(
        &mut self,
        args: &[String],
        _: &dyn System,
        out: &mut dyn Output,
    ) -> CommandResult {
        if args.is_empty() {
            let mut patterns = String::new();
            for pattern in Pattern::ALL {
                let current = pattern == self.appearance.pattern;
                let note = if current { " (current)" } else { "" };
                patterns.push_str(&format!("{}{note}  ", pattern.name()));
            }
            field(out, "Patterns", patterns.trim_end());
            let names: Vec<&str> = COLORS.iter().map(|(name, _, _)| *name).collect();
            field(out, "Colors", &names.join(" "));
            field(out, "", "or any value like ff8800");
            out.line(
                Style::Dim,
                "Combine a pattern and up to two colors. Example: wallpaper waves orange gray",
            );
            out.line(
                Style::Dim,
                "wallpaper default goes back to the theme's own.",
            );
            return Ok(Effect::None);
        }
        self.appearance
            .set_wallpaper(args.iter().map(String::as_str))
            .map_err(Failure::Message)?;
        Ok(Effect::UseAppearance(self.appearance))
    }

    fn keyboard(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        let effect = match args {
            [] => Effect::None,
            [name] => {
                self.layout = Layout::from_name(name).ok_or(Failure::Usage)?;
                Effect::UseLayout(self.layout)
            }
            _ => return Err(Failure::Usage),
        };
        out.line(
            Style::Text,
            &format!("{} layout", self.layout.description()),
        );
        Ok(effect)
    }

    // Commands about the assistant.

    fn ai(&mut self, args: &[String], system: &dyn System, out: &mut dyn Output) -> CommandResult {
        match args {
            [] => {}
            [action] if action == "on" || action == "off" => {
                self.assistant.set_enabled(action == "on");
                let outcome = match self.assistant.state() {
                    State::Locked => Outcome::Rejected,
                    State::On | State::Off => Outcome::Allowed,
                };
                self.record(system, outcome, &format!("ai {action}"));
            }
            [action] if action == "lock" => {
                self.assistant.lock();
                self.record(system, Outcome::Allowed, "ai lock");
            }
            _ => return Err(Failure::Usage),
        }
        let state = match self.assistant.state() {
            State::Off => "off. Turn it on with: ai on",
            State::On => "on. Try: ask how much memory is left",
            State::Locked => "locked until the next restart",
        };
        field(out, "Assistant", state);
        field(out, "Provider", self.assistant.provider_name());
        for tool in TOOLS {
            let allowed = decide(Subject::Assistant, tool.capability) == Decision::Allow;
            let (style, text) = if allowed {
                (Style::Accent, "allowed")
            } else {
                (Style::Error, "denied")
            };
            out.write(Style::Text, &format!("  {:<16}", tool.name));
            out.write(style, &format!("{text:<9}"));
            out.line(Style::Dim, tool.description);
        }
        Ok(Effect::None)
    }

    fn ask(&mut self, args: &[String], system: &dyn System, out: &mut dyn Output) -> CommandResult {
        if args.is_empty() {
            return Err(Failure::Usage);
        }
        let request = args.join(" ");
        let now = system.uptime_ms();
        let result = self
            .assistant
            .process(&request, &Cancel::new(), &mut self.audit, now);
        let operation = result.map_err(|refusal| {
            Failure::Message(match refusal {
                Refusal::Off => "The assistant is off. Turn it on with: ai on".to_string(),
                Refusal::Locked => "The assistant is locked until the next restart.".to_string(),
                Refusal::Denied(tool) => format!(
                    "Denied: the assistant may not use {}. This was logged.",
                    tool.name
                ),
                Refusal::NotUnderstood => {
                    "No keyword matches. The offline stand-in only knows a few words.".to_string()
                }
                Refusal::InvalidArgument => "The request does not name a file.".to_string(),
                Refusal::InvalidRequest | Refusal::UnknownTool | Refusal::Cancelled => {
                    "The request was rejected.".to_string()
                }
            })
        })?;
        out.line(Style::Dim, &format!("[{}]", operation.tool.name));
        let argument = operation.argument;
        match operation.tool.id {
            ToolId::SystemInfo => self.info(&[], system, out),
            ToolId::MemoryStatus => self.memory(&[], system, out),
            ToolId::Uptime => self.uptime(&[], system, out),
            ToolId::ListFiles => self.ls(&[], system, out),
            ToolId::ReadFile => self.cat(argument.as_slice(), system, out),
            // The policy already refused these. Never run them, even if it
            // changes and this code does not.
            ToolId::DeleteFile | ToolId::PowerOff => {
                Err(Failure::Message("The request was rejected.".to_string()))
            }
        }
    }

    // Commands about power.

    fn reboot(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        no_arguments(args)?;
        self.ask_to_confirm(PowerAction::Restart, "restart", out)
    }

    fn shutdown(&mut self, args: &[String], _: &dyn System, out: &mut dyn Output) -> CommandResult {
        no_arguments(args)?;
        self.ask_to_confirm(PowerAction::ShutDown, "turn off", out)
    }

    fn ask_to_confirm(
        &mut self,
        action: PowerAction,
        verb: &str,
        out: &mut dyn Output,
    ) -> CommandResult {
        let message = format!("This will {verb} the machine. Files in memory will be lost.");
        out.line(Style::Warning, &message);
        self.pending = Some(action);
        Ok(Effect::None)
    }

    fn answer(
        &mut self,
        action: PowerAction,
        answer: &str,
        system: &dyn System,
        out: &mut dyn Output,
    ) -> Effect {
        if !answer.trim().eq_ignore_ascii_case("yes") {
            self.record(system, Outcome::Declined, action.name());
            out.line(Style::Text, "Cancelled.");
            return Effect::None;
        }
        self.record(system, Outcome::Confirmed, action.name());
        match action {
            PowerAction::ShutDown => Effect::ShutDown,
            PowerAction::Restart => Effect::Restart,
        }
    }
}

/// The directory of the programs.
fn programs() -> Result<Path, FsError> {
    Path::root().resolve(PROGRAMS)
}

fn on(path: &Path, error: FsError) -> Failure {
    Failure::File(path.to_string(), error)
}

fn no_arguments(args: &[String]) -> Result<(), Failure> {
    if args.is_empty() {
        Ok(())
    } else {
        Err(Failure::Usage)
    }
}

fn field(out: &mut dyn Output, label: &str, value: &str) {
    out.write(Style::Dim, &format!("  {label:<18}"));
    out.line(Style::Text, value);
}

fn find_command(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// Extends `word` as far as all candidates that start with it agree. A single
/// candidate is completed with its suffix.
fn complete_from(word: &str, candidates: impl Iterator<Item = (String, char)>) -> Option<String> {
    let matches: Vec<(String, char)> = candidates
        .filter(|(name, _)| name.starts_with(word))
        .collect();
    let (first, suffix) = matches.first()?;
    if matches.len() == 1 {
        return Some(format!("{first}{suffix}"));
    }
    let common: String = first
        .char_indices()
        .take_while(|&(index, character)| {
            matches
                .iter()
                .all(|(name, _)| name[index..].starts_with(character))
        })
        .map(|(_, character)| character)
        .collect();
    (common.len() > word.len()).then_some(common)
}

#[derive(Debug, PartialEq, Eq)]
struct UnclosedQuote;

/// Splits a line at spaces. Quotes, single or double, keep words together.
fn split_words(line: &str) -> Result<Vec<String>, UnclosedQuote> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for character in line.chars() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => word.get_or_insert_default().push(character),
            None if character == '"' || character == '\'' => {
                quote = Some(character);
                word.get_or_insert_default();
            }
            None if character.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(character),
        }
    }
    if quote.is_some() {
        return Err(UnclosedQuote);
    }
    words.extend(word);
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::InitialFiles;
    use crate::program::Fault;
    use crate::system::{MemoryInfo, Meter, NetworkInfo, SystemInfo};

    #[derive(Default)]
    struct FakeSystem {
        info: SystemInfo,
        clock: Option<i64>,
        network: Option<NetworkInfo>,
    }

    impl System for FakeSystem {
        fn info(&self) -> &SystemInfo {
            &self.info
        }

        fn memory(&self) -> MemoryInfo {
            MemoryInfo {
                physical: Meter {
                    used: 1 << 20,
                    total: 1 << 29,
                },
                heap: Meter {
                    used: 4096,
                    total: 1 << 25,
                },
                regions: vec![("usable", 1 << 29)],
            }
        }

        fn uptime_ms(&self) -> u64 {
            61_000
        }

        fn unix_time(&self) -> Option<i64> {
            self.clock
        }

        fn network(&self) -> Option<&NetworkInfo> {
            self.network.as_ref()
        }
    }

    #[derive(Default)]
    struct Printed(String);

    impl Output for Printed {
        fn write(&mut self, _: Style, text: &str) {
            self.0.push_str(text);
        }
    }

    fn run(shell: &mut Shell, line: &str) -> (Effect, String) {
        let mut out = Printed::default();
        let effect = shell.execute(line, &FakeSystem::default(), &mut out);
        (effect, out.0)
    }

    fn output(shell: &mut Shell, line: &str) -> String {
        let (effect, text) = run(shell, line);
        assert_eq!(effect, Effect::None, "{line}");
        text
    }

    fn shell() -> Shell {
        let mut files = InitialFiles::new("0.2.0");
        files.add_program("hello", b"image").unwrap();
        files.add_program("probe", b"other").unwrap();
        Shell::new(Box::new(files.finish()), Layout::Us, Appearance::default())
    }

    #[test]
    fn words_and_quotes() {
        let split = |line| split_words(line).unwrap();
        assert_eq!(split("  a  b\tc "), ["a", "b", "c"]);
        assert_eq!(
            split(r#"write f "two  words" it's fine'"#),
            ["write", "f", "two  words", "its fine"]
        );
        assert_eq!(split(r#"echo """#), ["echo", ""]);
        assert!(split("").is_empty());
        assert_eq!(split_words("echo 'open"), Err(UnclosedQuote));
    }

    #[test]
    fn every_command_is_unique_documented_and_permitted() {
        for (index, command) in COMMANDS.iter().enumerate() {
            assert!(command.usage.starts_with(command.name));
            assert!(
                command.usage.len() <= 22,
                "{} breaks the help table",
                command.name
            );
            assert!(!command.summary.is_empty());
            assert!(
                COMMANDS[index + 1..]
                    .iter()
                    .all(|other| other.name != command.name)
            );
            assert_ne!(
                decide(Subject::Operator, command.capability),
                Decision::Deny
            );
        }
        let help = output(&mut shell(), "help");
        assert!(COMMANDS.iter().all(|command| help.contains(command.usage)));
    }

    /// Whatever is typed, commands answer instead of crashing.
    #[test]
    fn no_command_panics_on_odd_arguments() {
        for command in COMMANDS {
            for arguments in [
                "",
                "x",
                "x y",
                "x y z",
                "/",
                "..",
                "\"\"",
                "'a b'",
                "/system ñ",
            ] {
                let mut shell = shell();
                run(&mut shell, &format!("{} {arguments}", command.name));
                run(&mut shell, "no");
            }
        }
    }

    #[test]
    fn unknown_input_is_explained() {
        let mut shell = shell();
        assert!(output(&mut shell, "sudo rm -rf /").contains("Unknown command: sudo"));
        assert!(output(&mut shell, "echo \"open").contains("quote"));
        assert!(output(&mut shell, "version now").contains("Usage: version"));
        assert_eq!(output(&mut shell, "   "), "");
    }

    #[test]
    fn information_commands() {
        let mut shell = shell();
        assert_eq!(output(&mut shell, "uptime"), "1 min 1 s\n");
        assert_eq!(output(&mut shell, "echo a  b"), "a b\n");
        assert!(output(&mut shell, "memory").contains("511 MiB free"));
        assert!(output(&mut shell, "date").contains("no clock"));
        let mut out = Printed::default();
        let system = FakeSystem {
            clock: Some(0),
            ..FakeSystem::default()
        };
        shell.execute("date", &system, &mut out);
        assert_eq!(out.0, "1970-01-01 00:00:00 UTC\n");
    }

    #[test]
    fn files_through_the_shell() {
        let mut shell = shell();
        assert_eq!(output(&mut shell, "cd home"), "");
        assert_eq!(output(&mut shell, "pwd"), "/home\n");
        assert_eq!(output(&mut shell, "write notes one two"), "");
        assert_eq!(output(&mut shell, "append notes three"), "");
        assert_eq!(output(&mut shell, "cat /home/notes"), "one two\nthree\n");
        assert!(output(&mut shell, "ls").contains("notes"));
        assert!(output(&mut shell, "cd notes").contains("not a directory"));
        assert!(output(&mut shell, "rm /home").contains("inside"));
        assert!(output(&mut shell, "cat nothing").contains("no such file"));
        assert!(output(&mut shell, "rm /system/version").contains("read-only"));
        assert_eq!(output(&mut shell, "rm notes"), "");
        assert_eq!(output(&mut shell, "ls"), "(empty)\n");
    }

    #[test]
    fn power_commands_need_an_explicit_yes() {
        let mut shell = shell();
        for refusal in ["", "y", "no", "shutdown"] {
            assert!(output(&mut shell, "shutdown").contains("turn off"));
            assert_eq!(output(&mut shell, refusal), "Cancelled.\n");
        }
        output(&mut shell, "shutdown");
        assert_eq!(run(&mut shell, " YES ").0, Effect::ShutDown);
        output(&mut shell, "reboot");
        assert_eq!(run(&mut shell, "yes").0, Effect::Restart);
        assert_eq!(
            output(&mut shell, "yes"),
            "Unknown command: yes. Type help to see the list.\n"
        );
    }

    #[test]
    fn cancelling_drops_the_pending_operation() {
        let mut shell = shell();
        output(&mut shell, "shutdown");
        shell.cancel(&FakeSystem::default());
        assert!(output(&mut shell, "yes").contains("Unknown command"));
        assert!(output(&mut shell, "audit").contains("declined"));
    }

    #[test]
    fn assistant_cannot_do_more_than_read() {
        let mut shell = shell();
        assert!(output(&mut shell, "ask memory").contains("is off"));
        output(&mut shell, "ai on");
        assert!(output(&mut shell, "ask how much memory is left").contains("Physical"));
        assert!(output(&mut shell, "ask read /system/version").contains("CLOS 0.2.0"));
        assert!(output(&mut shell, "ask shut down").contains("Denied"));
        output(&mut shell, "write /home/keep me");
        assert!(output(&mut shell, "ask delete /home/keep").contains("Denied"));
        assert_eq!(output(&mut shell, "cat /home/keep"), "me\n");
        let audit = output(&mut shell, "audit");
        assert!(audit.contains("power.off") && audit.contains("files.delete"));
        output(&mut shell, "ai lock");
        assert!(output(&mut shell, "ai on").contains("locked"));
        assert!(output(&mut shell, "ask memory").contains("locked"));
    }

    #[test]
    fn completion() {
        let mut shell = shell();
        output(&mut shell, "write /home/report x");
        output(&mut shell, "write /home/readings x");
        for (line, expected) in [
            ("vers", Some("version ")),
            ("run h", Some("run hello ")),
            ("run /programs/p", Some("run /programs/probe ")),
            ("cat h", Some("cat home/")),
            ("  shut", Some("  shutdown ")),
            ("re", Some("reboot ")),
            ("ru", Some("run ")),
            ("a", None),
            ("zzz", None),
            ("cat /sys", Some("cat /system/")),
            ("cat /home/r", Some("cat /home/re")),
            ("cat /home/re", None),
            ("cat /home/rep", Some("cat /home/report ")),
            ("cat /missing/x", None),
        ] {
            assert_eq!(shell.complete(line).as_deref(), expected, "{line:?}");
        }
    }

    #[test]
    fn effects_are_left_to_the_kernel() {
        let mut shell = shell();
        assert_eq!(run(&mut shell, "clear").0, Effect::ClearScreen);
        let look = |shell: &mut Shell, line: &str| match run(shell, line).0 {
            Effect::UseAppearance(look) => look,
            other => panic!("{line}: {other:?}"),
        };
        assert_eq!(look(&mut shell, "theme clay light").palette.name, "clay");
        assert_eq!(look(&mut shell, "accent #123456").accent, Some(0x123456));
        assert_eq!(
            look(&mut shell, "wallpaper waves naranja gris").pattern,
            Pattern::Waves
        );
        assert!(output(&mut shell, "theme").contains("graphite"));
        assert!(output(&mut shell, "wallpaper").contains("waves (current)"));
        assert!(output(&mut shell, "accent").contains("Usage"));
        assert!(output(&mut shell, "wallpaper mauve").contains("not a color"));
        assert!(output(&mut shell, "theme blue").contains("no theme"));
    }

    #[test]
    fn programs_can_be_started_by_name() {
        let mut shell = shell();
        for line in ["hello a b", "run hello a b"] {
            let Effect::Run(launch) = run(&mut shell, line).0 else {
                panic!("{line}");
            };
            assert_eq!(
                (launch.name.as_str(), launch.argument.as_str()),
                ("hello", "a b")
            );
        }
        for line in ["nothing", "../README", "/programs/hello", "..", "."] {
            assert!(
                output(&mut shell, line).contains("Unknown command"),
                "{line}"
            );
        }
    }

    #[test]
    fn network_commands() {
        let mut shell = shell();
        assert!(output(&mut shell, "net").contains("no network card"));
        assert_eq!(
            run(&mut shell, "lookup Example.com").0,
            Effect::Lookup("example.com".into())
        );
        for line in ["lookup localhost", "lookup 10.0.2.2", "lookup"] {
            output(&mut shell, line);
        }
        let system = FakeSystem {
            network: Some(NetworkInfo {
                address: Some("10.0.2.15".into()),
                ..Default::default()
            }),
            ..FakeSystem::default()
        };
        let mut out = Printed::default();
        shell.execute("net", &system, &mut out);
        assert!(out.0.contains("10.0.2.15") && out.0.contains("none yet"));
        let state = |system: &dyn System| {
            let services = shell.services(system);
            services
                .iter()
                .find(|service| service.name == "Network")
                .unwrap()
                .state
        };
        assert_eq!(state(&system), ServiceState::Running);
        assert_eq!(state(&FakeSystem::default()), ServiceState::Off);
    }

    #[test]
    fn keyboard_layout_can_be_changed() {
        let mut shell = shell();
        assert_eq!(output(&mut shell, "keyboard"), "US layout\n");
        let (effect, text) = run(&mut shell, "keyboard latam");
        assert_eq!(effect, Effect::UseLayout(Layout::LatinAmerican));
        assert_eq!(text, "Latin American layout\n");
        assert_eq!(output(&mut shell, "keyboard"), text);
        assert!(output(&mut shell, "keyboard dvorak").contains("Usage"));
        assert_eq!(shell.keyboard_layout(), Layout::LatinAmerican);
    }

    fn launch(shell: &mut Shell, line: &str) -> Launch {
        match run(shell, line) {
            (Effect::Run(launch), text) if text.is_empty() => launch,
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn programs_are_found_by_name_or_path() {
        let mut shell = shell();
        for line in [
            "run hello",
            "run /programs/hello",
            "run programs/../programs/hello",
        ] {
            let program = launch(&mut shell, line);
            assert_eq!(
                (program.name.as_str(), &program.image[..]),
                ("hello", &b"image"[..])
            );
            assert_eq!(program.argument, "");
        }
        assert_eq!(launch(&mut shell, "run hello 'a  b' c").argument, "a  b c");
        output(&mut shell, "cd home");
        assert_eq!(launch(&mut shell, "run probe").image, b"other");
    }

    #[test]
    fn nothing_but_the_programs_of_the_iso_can_be_run() {
        let mut shell = shell();
        output(&mut shell, "write /home/hello x");
        for line in [
            "run /home/hello",
            "run /README",
            "run ./hello",
            "run /programs/../home/hello",
            "run /programs",
            "run /",
            "run ..",
        ] {
            let text = output(&mut shell, line);
            assert!(
                text.contains("only the programs in /programs"),
                "{line}: {text}"
            );
        }
        assert!(output(&mut shell, "run nothing").contains("no such file"));
        assert!(output(&mut shell, "run").contains("Usage"));
        assert!(output(&mut shell, "write /programs/x y").contains("read-only"));
        assert!(output(&mut shell, "rm /programs/hello").contains("read-only"));
    }

    #[test]
    fn endings_are_explained_and_audited() {
        let mut shell = shell();
        let system = FakeSystem::default();
        let fault = Fault {
            vector: 14,
            name: "page fault",
            error_code: 5,
            address: Some(0x1000),
            instruction: 0,
        };
        for (ending, expected) in [
            (Ok(Ending::Exited(0)), ""),
            (Ok(Ending::Exited(3)), "probe ended with code 3.\n"),
            (Ok(Ending::Stopped), "probe was stopped.\n"),
            (
                Ok(Ending::Crashed(fault)),
                "probe was stopped: it tried to read protected memory at 0x1000.\n",
            ),
            (Err("not a program".to_string()), "probe: not a program\n"),
        ] {
            let mut out = Printed::default();
            shell.program_ended("probe", ending, &system, &mut out);
            assert_eq!(out.0, expected);
        }
        shell.program_denied("probe", Capability::ControlPower, &system);
        let audit = output(&mut shell, "audit");
        for text in ["rejected", "page fault at 0x1000", "probe: control power"] {
            assert!(audit.contains(text), "{audit}");
        }
        assert_eq!(audit.matches("program ").count(), 2, "{audit}");
    }
}
