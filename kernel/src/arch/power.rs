//! Shutdown and restart.

use clos_core::acpi::{self, AcpiError, PowerFeatures, SoftOff, TableMemory};
use core::sync::atomic::{AtomicBool, Ordering};
use spin::Once;
use x86_64::instructions::port::Port;

use super::timer;
use crate::boot;
use crate::memory::physical_to_virtual;

static FEATURES: Once<PowerFeatures> = Once::new();
static TESTING: AtomicBool = AtomicBool::new(false);

/// Firmware tables, reachable only where the memory map says they are mapped.
struct FirmwareMemory;

impl TableMemory for FirmwareMemory {
    fn read(&self, address: u64, length: usize) -> Option<&[u8]> {
        if !boot::is_mapped_table(address, length as u64) {
            return None;
        }
        // SAFETY: the range lies inside a region that the bootloader maps in
        // the direct map and that CLOS never writes to.
        Some(unsafe {
            core::slice::from_raw_parts(physical_to_virtual(address) as *const u8, length)
        })
    }
}

/// Looks for the machine's power controls in the ACPI tables.
///
/// `rsdp` is the virtual address of the root pointer in the direct map.
pub fn init(rsdp: Option<u64>) -> Result<PowerFeatures, AcpiError> {
    let physical = rsdp
        .and_then(|address| address.checked_sub(physical_to_virtual(0)))
        .ok_or(AcpiError::BadRootPointer)?;
    let features = acpi::power_features(&FirmwareMemory, physical)?;
    Ok(*FEATURES.call_once(|| features))
}

/// Tries to turn the machine off. Returns only if that did not work.
pub fn shut_down() {
    if let Some(soft_off) = FEATURES.get().and_then(|features| features.soft_off) {
        enter_soft_off(&soft_off);
        timer::sleep_ms(500);
    }
}

fn enter_soft_off(soft_off: &SoftOff) {
    const ACPI_MODE: u16 = 1;
    const SLEEP_TYPE_MASK: u16 = 0b111 << 10;
    const SLEEP_ENABLE: u16 = 1 << 13;

    let mut control_a = Port::<u16>::new(soft_off.control_a);
    // SAFETY: the firmware's tables name these ports for exactly this purpose.
    unsafe {
        if let Some(enable) = soft_off.enable
            && control_a.read() & ACPI_MODE == 0
        {
            Port::<u8>::new(enable.port).write(enable.value);
            for _ in 0..300 {
                if control_a.read() & ACPI_MODE != 0 {
                    break;
                }
                timer::sleep_ms(10);
            }
        }
        let value = control_a.read() & !SLEEP_TYPE_MASK;
        control_a.write(value | (u16::from(soft_off.sleep_type_a) << 10) | SLEEP_ENABLE);
        if let Some(port) = soft_off.control_b {
            let mut control_b = Port::<u16>::new(port);
            let value = control_b.read() & !SLEEP_TYPE_MASK;
            control_b.write(value | (u16::from(soft_off.sleep_type_b) << 10) | SLEEP_ENABLE);
        }
    }
}

/// Restarts the machine, trying progressively blunter methods.
pub fn restart() -> ! {
    if let Some(reset) = FEATURES.get().and_then(|features| features.reset) {
        // SAFETY: the firmware's tables name this port as the reset register.
        unsafe { Port::<u8>::new(reset.port).write(reset.value) };
        timer::sleep_ms(200);
    }
    const PULSE_RESET_LINE: u8 = 0xfe;
    // SAFETY: standard keyboard controller command that resets the CPU.
    unsafe { Port::<u8>::new(0x64).write(PULSE_RESET_LINE) };
    timer::sleep_ms(200);
    // SAFETY: with an empty IDT the breakpoint cannot be delivered, which makes
    // the CPU reset itself. Nothing runs after that.
    unsafe {
        let empty = x86_64::structures::DescriptorTablePointer {
            limit: 0,
            base: x86_64::VirtAddr::zero(),
        };
        x86_64::instructions::tables::lidt(&empty);
        x86_64::instructions::interrupts::int3();
    }
    super::halt_forever()
}

/// Result reported to the test runner through QEMU's `isa-debug-exit` device.
#[derive(Clone, Copy, Debug)]
#[repr(u32)]
pub enum TestOutcome {
    Passed = 0x10,
    Panicked = 0x11,
}

/// Marks this boot as an automated test (`clos.test=...` on the command line).
pub fn set_testing() {
    TESTING.store(true, Ordering::Relaxed);
}

/// Ends the emulator during automated tests. Does nothing otherwise.
pub fn exit_emulator_if_testing(outcome: TestOutcome) {
    if TESTING.load(Ordering::Relaxed) {
        // SAFETY: only reached in test boots, where QEMU provides the device.
        unsafe { Port::<u32>::new(0xf4).write(outcome as u32) };
    }
}
