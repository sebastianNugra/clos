//! Permission policy and audit log.
//!
//! CLOS 0.1 runs everything in kernel mode, so this policy is enforced by code
//! that checks it, not by the CPU. It is still the single place that decides
//! what the operator and the assistant may do, and it cannot be changed while
//! the system runs.

use alloc::collections::VecDeque;
use alloc::string::String;

/// Who asks for an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    /// The person at the keyboard.
    Operator,
    /// The AI assistant, whatever provider is behind it.
    Assistant,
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
    ChangePolicy,
    AccessHardware,
}

impl Capability {
    pub const ALL: [Capability; 8] = [
        Capability::ReadSystemInfo,
        Capability::ReadFiles,
        Capability::WriteFiles,
        Capability::ChangePreferences,
        Capability::ControlAssistant,
        Capability::ControlPower,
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
            ReadSystemInfo | ReadFiles | WriteFiles | ChangePreferences | ControlAssistant,
        ) => Decision::Allow,
        (Subject::Operator, ControlPower) => Decision::Confirm,
        (Subject::Assistant, ReadSystemInfo | ReadFiles) => Decision::Allow,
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
}

impl Outcome {
    pub const fn name(self) -> &'static str {
        match self {
            Outcome::Allowed => "allowed",
            Outcome::Confirmed => "confirmed",
            Outcome::Declined => "declined",
            Outcome::Denied => "denied",
            Outcome::Rejected => "rejected",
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

    #[test]
    fn assistant_can_only_read() {
        for capability in Capability::ALL {
            let expected = match capability {
                Capability::ReadSystemInfo | Capability::ReadFiles => Decision::Allow,
                _ => Decision::Deny,
            };
            assert_eq!(
                decide(Subject::Assistant, capability),
                expected,
                "{capability:?}"
            );
        }
    }

    #[test]
    fn nobody_gets_the_most_dangerous_capabilities() {
        for subject in [Subject::Operator, Subject::Assistant] {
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
