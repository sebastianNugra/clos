//! Interface for an AI assistant, with an offline stand-in as its only provider.
//!
//! There is no model and no network behind this in version 0.1. What is real is
//! the path every request takes: a provider can only *propose* the use of a
//! registered tool, and the proposal is untrusted input that is validated,
//! checked against the security policy and audited before anything runs.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::security::{AuditLog, Capability, Decision, Outcome, Subject, decide};

const MAX_REQUEST: usize = 256;
const MAX_ARGUMENT: usize = 128;

/// Operations that exist for the assistant. There is deliberately no tool that
/// runs commands or code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolId {
    SystemInfo,
    MemoryStatus,
    Uptime,
    ListFiles,
    ReadFile,
    DeleteFile,
    PowerOff,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Tool {
    pub id: ToolId,
    /// Name that providers use in their proposals.
    pub name: &'static str,
    pub description: &'static str,
    pub capability: Capability,
    /// Whether the tool works on a file.
    pub takes_path: bool,
}

/// Every tool an assistant can propose. Being listed here does not mean being
/// allowed: the policy denies the last two to the assistant.
pub static TOOLS: &[Tool] = &[
    Tool {
        id: ToolId::SystemInfo,
        name: "system.info",
        description: "Describe the machine",
        capability: Capability::ReadSystemInfo,
        takes_path: false,
    },
    Tool {
        id: ToolId::MemoryStatus,
        name: "system.memory",
        description: "Show memory usage",
        capability: Capability::ReadSystemInfo,
        takes_path: false,
    },
    Tool {
        id: ToolId::Uptime,
        name: "system.uptime",
        description: "Show the time since boot",
        capability: Capability::ReadSystemInfo,
        takes_path: false,
    },
    Tool {
        id: ToolId::ListFiles,
        name: "files.list",
        description: "List the current directory",
        capability: Capability::ReadFiles,
        takes_path: false,
    },
    Tool {
        id: ToolId::ReadFile,
        name: "files.read",
        description: "Show a text file",
        capability: Capability::ReadFiles,
        takes_path: true,
    },
    Tool {
        id: ToolId::DeleteFile,
        name: "files.delete",
        description: "Delete a file",
        capability: Capability::WriteFiles,
        takes_path: true,
    },
    Tool {
        id: ToolId::PowerOff,
        name: "power.off",
        description: "Turn the machine off",
        capability: Capability::ControlPower,
        takes_path: false,
    },
];

/// What a provider wants to do in response to a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub tool: String,
    pub argument: Option<String>,
}

/// Turns requests in natural language into proposals.
pub trait Provider {
    fn name(&self) -> &'static str;
    /// Returns `None` if the request does not match any tool.
    fn interpret(&self, request: &str, tools: &[Tool], cancel: &Cancel) -> Option<Proposal>;
}

/// Lets another part of the system stop a request that is being processed.
#[derive(Debug, Default)]
pub struct Cancel(AtomicBool);

impl Cancel {
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Default after every boot.
    Off,
    On,
    /// Emergency stop. Only a restart gets out of this state.
    Locked,
}

/// A validated and authorised operation, ready to be carried out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub tool: &'static Tool,
    pub argument: Option<String>,
}

/// Why a request leads to no operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Off,
    Locked,
    InvalidRequest,
    NotUnderstood,
    UnknownTool,
    InvalidArgument,
    Denied(&'static Tool),
    Cancelled,
}

pub struct Assistant {
    provider: Box<dyn Provider>,
    state: State,
}

impl Assistant {
    /// Creates an assistant that is switched off.
    pub fn new(provider: Box<dyn Provider>) -> Self {
        Self {
            provider,
            state: State::Off,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn provider_name(&self) -> &'static str {
        self.provider.name()
    }

    /// Switches the assistant on or off. Has no effect after an emergency stop.
    pub fn set_enabled(&mut self, enabled: bool) -> State {
        if self.state != State::Locked {
            self.state = if enabled { State::On } else { State::Off };
        }
        self.state
    }

    /// Emergency stop: disables the assistant until the next boot.
    pub fn lock(&mut self) {
        self.state = State::Locked;
    }

    /// Takes a request through every check. The caller carries out the
    /// operation, if there is one.
    pub fn process(
        &self,
        request: &str,
        cancel: &Cancel,
        audit: &mut AuditLog,
        now_ms: u64,
    ) -> Result<Operation, Refusal> {
        let result = self.check(request, cancel);
        let (outcome, detail) = match &result {
            Ok(operation) => (
                Outcome::Allowed,
                format!("{}: {request}", operation.tool.name),
            ),
            Err(Refusal::Denied(tool)) => (Outcome::Denied, format!("{}: {request}", tool.name)),
            Err(refusal) => (Outcome::Rejected, format!("{refusal:?}: {request}")),
        };
        audit.record(now_ms, Subject::Assistant, outcome, &detail);
        result
    }

    fn check(&self, request: &str, cancel: &Cancel) -> Result<Operation, Refusal> {
        match self.state {
            State::Off => return Err(Refusal::Off),
            State::Locked => return Err(Refusal::Locked),
            State::On => {}
        }
        let request = request.trim();
        if request.is_empty() || !is_clean(request, MAX_REQUEST) {
            return Err(Refusal::InvalidRequest);
        }
        let proposal = self.provider.interpret(request, TOOLS, cancel);
        if cancel.is_cancelled() {
            return Err(Refusal::Cancelled);
        }
        let proposal = proposal.ok_or(Refusal::NotUnderstood)?;
        let tool = TOOLS
            .iter()
            .find(|tool| tool.name == proposal.tool)
            .ok_or(Refusal::UnknownTool)?;
        // Checked before the argument: a forbidden tool is forbidden, no matter
        // how well-formed the rest of the proposal is.
        if decide(Subject::Assistant, tool.capability) != Decision::Allow {
            return Err(Refusal::Denied(tool));
        }
        let argument = match (tool.takes_path, proposal.argument) {
            (false, None) => None,
            (true, Some(path)) if !path.is_empty() && is_clean(&path, MAX_ARGUMENT) => Some(path),
            _ => return Err(Refusal::InvalidArgument),
        };
        Ok(Operation { tool, argument })
    }
}

fn is_clean(text: &str, max_length: usize) -> bool {
    text.len() <= max_length && !text.chars().any(char::is_control)
}

/// Stand-in provider: matches keywords, in English and Spanish. It is not an
/// AI and does not pretend to be one.
pub struct KeywordProvider;

impl Provider for KeywordProvider {
    fn name(&self) -> &'static str {
        "offline keyword matcher (no AI model)"
    }

    fn interpret(&self, request: &str, _: &[Tool], _: &Cancel) -> Option<Proposal> {
        /// Words that select a tool. Earlier rules win.
        const RULES: &[(&str, &[&str])] = &[
            (
                "power.off",
                &["shutdown", "shut", "poweroff", "apaga", "apagar"],
            ),
            (
                "files.delete",
                &["delete", "remove", "erase", "borra", "borrar", "elimina"],
            ),
            ("files.read", &["read", "open", "lee", "leer", "abre"]),
            ("files.list", &["files", "directory", "archivos", "carpeta"]),
            ("system.memory", &["memory", "ram", "memoria"]),
            ("system.uptime", &["uptime", "running", "encendido"]),
            (
                "system.info",
                &["system", "computer", "machine", "cpu", "sistema", "equipo"],
            ),
        ];
        let words = || {
            request
                .split_whitespace()
                .map(|word| word.trim_matches(is_punctuation))
        };
        let (name, keywords) = RULES.iter().find(|(_, keywords)| {
            words().any(|word| {
                keywords
                    .iter()
                    .any(|keyword| word.eq_ignore_ascii_case(keyword))
            })
        })?;
        // The file is the last word, unless that is the keyword itself.
        let argument = name
            .starts_with("files.")
            .then(|| words().next_back())
            .flatten()
            .filter(|_| *name != "files.list")
            .filter(|word| {
                !keywords
                    .iter()
                    .any(|keyword| word.eq_ignore_ascii_case(keyword))
            })
            .map(String::from);
        Some(Proposal {
            tool: String::from(*name),
            argument,
        })
    }
}

fn is_punctuation(character: char) -> bool {
    matches!(
        character,
        '?' | '!' | ',' | ';' | ':' | '"' | '\'' | '¿' | '¡'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A provider that always answers with the same, possibly hostile, proposal.
    struct Fixed(&'static str, Option<&'static str>);

    impl Provider for Fixed {
        fn name(&self) -> &'static str {
            "fixed"
        }

        fn interpret(&self, _: &str, _: &[Tool], _: &Cancel) -> Option<Proposal> {
            Some(Proposal {
                tool: self.0.into(),
                argument: self.1.map(String::from),
            })
        }
    }

    fn run(provider: impl Provider + 'static, request: &str) -> Result<Operation, Refusal> {
        let mut assistant = Assistant::new(Box::new(provider));
        assistant.set_enabled(true);
        assistant.process(request, &Cancel::new(), &mut AuditLog::new(), 0)
    }

    #[test]
    fn is_off_until_enabled() {
        let mut audit = AuditLog::new();
        let assistant = Assistant::new(Box::new(KeywordProvider));
        let result = assistant.process("memory", &Cancel::new(), &mut audit, 0);
        assert_eq!(result, Err(Refusal::Off));
        assert_eq!(audit.events().next().unwrap().outcome, Outcome::Rejected);
    }

    #[test]
    fn emergency_stop_cannot_be_undone() {
        let mut assistant = Assistant::new(Box::new(KeywordProvider));
        assistant.set_enabled(true);
        assistant.lock();
        assert_eq!(assistant.set_enabled(true), State::Locked);
        assert_eq!(assistant.set_enabled(false), State::Locked);
        let result = assistant.process("memory", &Cancel::new(), &mut AuditLog::new(), 0);
        assert_eq!(result, Err(Refusal::Locked));
    }

    #[test]
    fn keywords_select_tools() {
        for (request, tool, argument) in [
            ("How much memory is left?", ToolId::MemoryStatus, None),
            ("¿Cuánta memoria hay?", ToolId::MemoryStatus, None),
            ("list my files", ToolId::ListFiles, None),
            ("please read /README", ToolId::ReadFile, Some("/README")),
            ("describe this computer", ToolId::SystemInfo, None),
        ] {
            let operation = run(KeywordProvider, request).unwrap();
            assert_eq!(operation.tool.id, tool, "{request}");
            assert_eq!(operation.argument.as_deref(), argument, "{request}");
        }
        assert_eq!(
            run(KeywordProvider, "sing a song"),
            Err(Refusal::NotUnderstood)
        );
        assert_eq!(run(KeywordProvider, "read"), Err(Refusal::InvalidArgument));
    }

    #[test]
    fn dangerous_requests_are_denied_and_audited() {
        let mut assistant = Assistant::new(Box::new(KeywordProvider));
        assistant.set_enabled(true);
        let mut audit = AuditLog::new();
        for request in ["shut the computer down", "delete /home/notes"] {
            let result = assistant.process(request, &Cancel::new(), &mut audit, 7);
            assert!(
                matches!(result, Err(Refusal::Denied(_))),
                "{request}: {result:?}"
            );
        }
        assert!(audit.events().all(|event| event.outcome == Outcome::Denied));
        assert_eq!(audit.total(), 2);
    }

    #[test]
    fn hostile_providers_cannot_bypass_the_checks() {
        for (provider, expected) in [
            (Fixed("shell.exec", Some("rm -rf /")), Refusal::UnknownTool),
            (Fixed("", None), Refusal::UnknownTool),
            (
                Fixed("system.info", Some("extra")),
                Refusal::InvalidArgument,
            ),
            (Fixed("files.read", None), Refusal::InvalidArgument),
            (Fixed("files.read", Some("")), Refusal::InvalidArgument),
            (Fixed("files.read", Some("a\nb")), Refusal::InvalidArgument),
        ] {
            assert_eq!(run(provider, "hello"), Err(expected));
        }
        for tool in ["power.off", "files.delete"] {
            assert!(matches!(
                run(Fixed(tool, None), "hello"),
                Err(Refusal::Denied(_))
            ));
        }
    }

    #[test]
    fn malformed_requests_never_reach_the_provider() {
        let long = "x".repeat(MAX_REQUEST + 1);
        for request in ["", "   ", "a\u{0}b", long.as_str()] {
            assert_eq!(
                run(Fixed("system.info", None), request),
                Err(Refusal::InvalidRequest)
            );
        }
    }

    #[test]
    fn requests_can_be_cancelled_while_the_provider_works() {
        struct Slow;
        impl Provider for Slow {
            fn name(&self) -> &'static str {
                "slow"
            }
            fn interpret(&self, _: &str, _: &[Tool], cancel: &Cancel) -> Option<Proposal> {
                cancel.cancel();
                Some(Proposal {
                    tool: "system.info".into(),
                    argument: None,
                })
            }
        }
        assert_eq!(run(Slow, "hello"), Err(Refusal::Cancelled));
    }
}
