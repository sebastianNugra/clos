//! Permission policy and audit log.
//!
//! This is the single place that decides what the operator, the assistant and
//! programs may do, and it cannot be changed while the system runs.
//!
//! For programs, the CPU makes sure that there is no way around it: a system
//! call is the only thing they can do outside their own memory. The shell and
//! the assistant interface are part of the kernel, so for them the policy is
//! enforced only by the code that asks it.

use alloc::collections::VecDeque;
use alloc::string::String;

/// Who asks for an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    /// The person at the keyboard.
    Operator,
    /// The AI assistant, whatever provider is behind it.
    Assistant,
    /// A program in user mode, whoever started it.
    Program,
}

impl Subject {
    pub const ALL: [Subject; 3] = [Subject::Operator, Subject::Assistant, Subject::Program];

    pub const fn name(self) -> &'static str {
        match self {
            Subject::Operator => "operator",
            Subject::Assistant => "assistant",
            Subject::Program => "program",
        }
    }
}

/// What an operation needs to be allowed to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    ReadSystemInfo,
    ReadFiles,
    WriteFiles,
    ChangePreferences,
    ControlAssistant,
    ControlPower,
    RunPrograms,
    /// Write to the terminal.
    UseTerminal,
    /// Connect to servers. For programs, `grants` says to which ones.
    UseNetwork,
    /// Get a key of the operator. For programs, `grants` says which one.
    UseCredentials,
    ChangePolicy,
    AccessHardware,
}

impl Capability {
    pub const ALL: [Capability; 12] = [
        Capability::ReadSystemInfo,
        Capability::ReadFiles,
        Capability::WriteFiles,
        Capability::ChangePreferences,
        Capability::ControlAssistant,
        Capability::ControlPower,
        Capability::RunPrograms,
        Capability::UseTerminal,
        Capability::UseNetwork,
        Capability::UseCredentials,
        Capability::ChangePolicy,
        Capability::AccessHardware,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Capability::ReadSystemInfo => "read system information",
            Capability::ReadFiles => "read files",
            Capability::WriteFiles => "change files",
            Capability::ChangePreferences => "change preferences",
            Capability::ControlAssistant => "control the assistant",
            Capability::ControlPower => "control power",
            Capability::RunPrograms => "run programs",
            Capability::UseTerminal => "use the terminal",
            Capability::UseNetwork => "use the network",
            Capability::UseCredentials => "use credentials",
            Capability::ChangePolicy => "change the security policy",
            Capability::AccessHardware => "access hardware directly",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Only after the operator confirms this very operation.
    Confirm,
    Deny,
}

/// The policy. Anything that is not listed is denied.
pub const fn decide(subject: Subject, capability: Capability) -> Decision {
    use Capability::*;
    match (subject, capability) {
        (
            Subject::Operator,
            ReadSystemInfo | ReadFiles | WriteFiles | ChangePreferences | ControlAssistant
            | RunPrograms | UseTerminal | UseNetwork,
        ) => Decision::Allow,
        (Subject::Operator, ControlPower) => Decision::Confirm,
        (Subject::Assistant, ReadSystemInfo | ReadFiles) => Decision::Allow,
        (Subject::Program, ReadSystemInfo | UseTerminal | UseNetwork | UseCredentials) => {
            Decision::Allow
        }
        _ => Decision::Deny,
    }
}

/// How an audited operation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Allowed,
    Confirmed,
    Declined,
    Denied,
    Rejected,
    /// It was running and had to end.
    Stopped,
}

impl Outcome {
    pub const fn name(self) -> &'static str {
        match self {
            Outcome::Allowed => "allowed",
            Outcome::Confirmed => "confirmed",
            Outcome::Declined => "declined",
            Outcome::Denied => "denied",
            Outcome::Rejected => "rejected",
            Outcome::Stopped => "stopped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEvent {
    /// Grows by one with every event, so gaps reveal discarded events.
    pub sequence: u64,
    pub uptime_ms: u64,
    pub subject: Subject,
    pub outcome: Outcome,
    pub detail: String,
}

const MAX_EVENTS: usize = 128;
const MAX_DETAIL: usize = 80;

/// The most recent security-relevant events. There is no way to edit or clear
/// them, but they are kept in memory only.
#[derive(Default)]
pub struct AuditLog {
    events: VecDeque<AuditEvent>,
    next_sequence: u64,
}

impl AuditLog {
    pub const fn new() -> Self {
        Self {
            events: VecDeque::new(),
            next_sequence: 0,
        }
    }

    pub fn record(&mut self, uptime_ms: u64, subject: Subject, outcome: Outcome, detail: &str) {
        if self.events.len() == MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(AuditEvent {
            sequence: self.next_sequence,
            uptime_ms,
            subject,
            outcome,
            // Details can contain user input: no control characters, no floods.
            detail: detail
                .chars()
                .map(|character| {
                    if character.is_control() {
                        ' '
                    } else {
                        character
                    }
                })
                .take(MAX_DETAIL)
                .collect(),
        });
        self.next_sequence += 1;
    }

    /// Events from oldest to newest.
    pub fn events(&self) -> impl DoubleEndedIterator<Item = &AuditEvent> + ExactSizeIterator {
        self.events.iter()
    }

    /// Number of events recorded since boot.
    pub fn total(&self) -> u64 {
        self.next_sequence
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed_to(subject: Subject) -> Vec<Capability> {
        let mut allowed = Capability::ALL.to_vec();
        allowed.retain(|&capability| match decide(subject, capability) {
            Decision::Allow => true,
            Decision::Confirm => panic!("{subject:?} cannot be asked"),
            Decision::Deny => false,
        });
        allowed
    }

    #[test]
    fn assistant_can_only_read() {
        assert_eq!(
            allowed_to(Subject::Assistant),
            [Capability::ReadSystemInfo, Capability::ReadFiles]
        );
    }

    #[test]
    fn programs_cannot_touch_files_settings_or_hardware() {
        // `grants` narrows the last two down to one server and one key for each
        // program, and to nothing for most of them.
        assert_eq!(
            allowed_to(Subject::Program),
            [
                Capability::ReadSystemInfo,
                Capability::UseTerminal,
                Capability::UseNetwork,
                Capability::UseCredentials,
            ]
        );
    }

    #[test]
    fn capabilities_are_listed_in_order() {
        for (index, capability) in Capability::ALL.into_iter().enumerate() {
            assert_eq!(capability as usize, index);
        }
    }

    #[test]
    fn nobody_gets_the_most_dangerous_capabilities() {
        for subject in Subject::ALL {
            assert_eq!(decide(subject, Capability::ChangePolicy), Decision::Deny);
            assert_eq!(decide(subject, Capability::AccessHardware), Decision::Deny);
        }
    }

    #[test]
    fn power_needs_confirmation() {
        assert_eq!(
            decide(Subject::Operator, Capability::ControlPower),
            Decision::Confirm
        );
    }

    #[test]
    fn log_is_bounded_and_numbered() {
        let mut log = AuditLog::new();
        for index in 0..200 {
            log.record(index, Subject::Operator, Outcome::Allowed, "event");
        }
        assert_eq!(log.events().len(), MAX_EVENTS);
        assert_eq!(log.total(), 200);
        assert_eq!(
            log.events().next().unwrap().sequence,
            200 - MAX_EVENTS as u64
        );
    }

    #[test]
    fn details_are_sanitised() {
        let mut log = AuditLog::new();
        let hostile = format!("a\nb\u{1b}{}", "x".repeat(500));
        log.record(0, Subject::Assistant, Outcome::Denied, &hostile);
        let detail = &log.events().next().unwrap().detail;
        assert!(detail.starts_with("a b "));
        assert_eq!(detail.chars().count(), MAX_DETAIL);
    }
}
