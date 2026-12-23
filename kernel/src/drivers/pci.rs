//! Access to the configuration of PCI devices, through the legacy ports.
//!
//! CLOS looks at the first bus only, which is where QEMU puts devices unless it
//! is told otherwise.

use virtio_drivers::transport::pci::bus::{
    Command, ConfigurationAccess, DeviceFunction, DeviceFunctionInfo, PciRoot,
};
use x86_64::instructions::port::Port;

const ADDRESS: u16 = 0xcf8;
const DATA: u16 = 0xcfc;

/// The pair of ports. Only the boot code uses them, on a single CPU and never
/// from an interrupt.
pub struct Ports(());

impl Ports {
    fn select(device: DeviceFunction, offset: u8) {
        const ENABLE: u32 = 1 << 31;
        let address = ENABLE
            | u32::from(device.bus) << 16
            | u32::from(device.device) << 11
            | u32::from(device.function) << 8
            | u32::from(offset & !0b11);
        // SAFETY: only selects what the data port refers to.
        unsafe { Port::<u32>::new(ADDRESS).write(address) };
    }
}

impl ConfigurationAccess for Ports {
    fn read_word(&self, device: DeviceFunction, offset: u8) -> u32 {
        Self::select(device, offset);
        // SAFETY: reading configuration space has no side effects.
        unsafe { Port::<u32>::new(DATA).read() }
    }

    fn write_word(&mut self, device: DeviceFunction, offset: u8, data: u32) {
        Self::select(device, offset);
        // SAFETY: the callers follow the PCI specification.
        unsafe { Port::<u32>::new(DATA).write(data) };
    }

    unsafe fn unsafe_clone(&self) -> Self {
        Self(())
    }
}

pub type Root = PciRoot<Ports>;

pub fn root() -> Root {
    PciRoot::new(Ports(()))
}

/// Devices on the first bus.
pub fn devices(root: &Root) -> impl Iterator<Item = (DeviceFunction, DeviceFunctionInfo)> {
    root.enumerate_bus(0)
}

/// Lets a device answer at its registers and access memory by itself.
pub fn enable(root: &mut Root, device: DeviceFunction) {
    let (_, command) = root.get_status_command(device);
    root.set_command(
        device,
        command | Command::MEMORY_SPACE | Command::BUS_MASTER,
    );
}
