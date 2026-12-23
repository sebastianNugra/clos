//! What the shell needs to know about the machine it runs on.

use alloc::string::String;
use alloc::vec::Vec;

/// Facts that do not change while the system runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemInfo {
    pub version: &'static str,
    pub cpu: String,
    /// Virtual machine monitor, if there is one.
    pub hypervisor: Option<&'static str>,
    pub firmware: &'static str,
    pub bootloader: String,
    pub display: String,
    /// Kind of keyboard, if one was found.
    pub keyboard: Option<&'static str>,
}

/// A resource with a limited amount, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meter {
    pub used: u64,
    pub total: u64,
}

impl Meter {
    pub const fn free(&self) -> u64 {
        self.total.saturating_sub(self.used)
    }

    /// Whether less than a tenth is left.
    pub const fn is_nearly_full(&self) -> bool {
        self.used > self.total / 10 * 9
    }
}

/// Memory usage at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryInfo {
    /// Physical memory managed by the frame allocator.
    pub physical: Meter,
    pub heap: Meter,
    /// Total size of each kind of region in the boot memory map.
    pub regions: Vec<(&'static str, u64)>,
}

/// The network card and what the network told this machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkInfo {
    pub card: &'static str,
    pub hardware_address: String,
    /// Address, gateway and name server, once there are any.
    pub address: Option<String>,
    pub gateway: Option<String>,
    pub name_server: Option<String>,
}

/// State of a part of the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Off,
    /// Designed, but not implemented.
    Planned,
}

impl ServiceState {
    pub const fn name(self) -> &'static str {
        match self {
            ServiceState::Running => "running",
            ServiceState::Off => "off",
            ServiceState::Planned => "planned",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub name: &'static str,
    pub detail: &'static str,
    pub state: ServiceState,
}

/// Read-only view of the machine, implemented by the kernel.
pub trait System {
    fn info(&self) -> &SystemInfo;
    fn memory(&self) -> MemoryInfo;
    fn uptime_ms(&self) -> u64;
    /// Seconds since the Unix epoch, if the machine has a clock.
    fn unix_time(&self) -> Option<i64>;
    /// `None` without a network card that CLOS knows.
    fn network(&self) -> Option<&NetworkInfo>;
}
