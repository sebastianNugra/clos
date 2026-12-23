//! QEMU's `fw_cfg` device, which passes files to the virtual machine.

use alloc::vec::Vec;

use clos_core::fw_cfg::{self, FirmwareConfig};
use x86_64::instructions::port::Port;

use crate::arch::cpu;

struct Device;

impl FirmwareConfig for Device {
    fn select(&mut self, item: u16) {
        // SAFETY: QEMU reserves this port for selecting an item to read.
        unsafe { Port::<u16>::new(0x510).write(item) };
    }

    fn read(&mut self, buffer: &mut [u8]) {
        let mut data = Port::<u8>::new(0x511);
        for byte in buffer {
            // SAFETY: reading only advances the position in the item.
            *byte = unsafe { data.read() };
        }
    }
}

/// Reads a file that was given with `-fw_cfg`, up to `limit` bytes.
pub fn read_file(name: &str, limit: usize) -> Option<Vec<u8>> {
    // Other machines may have something else at these ports.
    cpu::hypervisor()?;
    fw_cfg::is_present(&mut Device).then(|| fw_cfg::read_file(&mut Device, name, limit))?
}
