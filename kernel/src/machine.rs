//! The kernel's answers to the shell's questions about the machine.

use alloc::format;
use alloc::string::ToString;
use alloc::vec::Vec;

use clos_core::system::{MemoryInfo, Meter, System, SystemInfo};

use crate::arch::{cpu, timer};
use crate::boot::{self, BootInfo};
use crate::memory::{frames, heap};

pub struct Machine {
    info: SystemInfo,
    boot_timestamp: Option<i64>,
    regions: Vec<(&'static str, u64)>,
}

impl Machine {
    pub fn new(boot: &BootInfo, keyboard_works: bool) -> Self {
        let mut regions: Vec<(&'static str, u64)> = Vec::new();
        for region in boot::memory_map() {
            let name = region.kind.name();
            match regions.iter_mut().find(|(known, _)| *known == name) {
                Some((_, total)) => *total += region.length,
                None => regions.push((name, region.length)),
            }
        }
        Self {
            info: SystemInfo {
                version: env!("CARGO_PKG_VERSION"),
                cpu: cpu::brand().as_str().to_string(),
                hypervisor: cpu::hypervisor(),
                firmware: boot.firmware.name(),
                bootloader: format!("{} {}", boot.bootloader_name, boot.bootloader_version),
                display: match boot.framebuffer {
                    Ok(screen) => format!("{} × {}", screen.width, screen.height),
                    Err(_) => "none".to_string(),
                },
                keyboard: if keyboard_works {
                    "PS/2, US layout"
                } else {
                    "not found"
                },
            },
            boot_timestamp: boot.boot_timestamp,
            regions,
        }
    }
}

impl System for Machine {
    fn info(&self) -> &SystemInfo {
        &self.info
    }

    fn memory(&self) -> MemoryInfo {
        let (physical, heap) = (frames::stats(), heap::stats());
        MemoryInfo {
            physical: Meter {
                used: physical.managed - physical.available,
                total: physical.managed,
            },
            heap: Meter {
                used: heap.used as u64,
                total: heap.size as u64,
            },
            regions: self.regions.clone(),
        }
    }

    fn uptime_ms(&self) -> u64 {
        timer::uptime_ms()
    }

    fn unix_time(&self) -> Option<i64> {
        Some(self.boot_timestamp? + (timer::uptime_ms() / 1000) as i64)
    }
}
