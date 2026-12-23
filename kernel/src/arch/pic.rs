//! Legacy 8259 interrupt controllers.
//!
//! Limine hands over with the local APIC enabled and LINT0 masked, a state in
//! which PIC interrupts never reach the CPU. CLOS runs on a single CPU and only
//! needs the timer and the keyboard, so it turns the local APIC off; the CPU
//! then takes interrupts directly from the PIC. Moving to the APIC is future
//! work, see docs/decisions/0003-legacy-pic.md.

use pic8259::ChainedPics;
use spin::Mutex;
use x86_64::instructions::port::Port;
use x86_64::registers::model_specific::Msr;

pub const FIRST_VECTOR: u8 = 32;
pub const IRQ_TIMER: u8 = 0;
pub const IRQ_KEYBOARD: u8 = 1;

const IA32_APIC_BASE: u32 = 0x1b;
const APIC_GLOBAL_ENABLE: u64 = 1 << 11;
const APIC_X2APIC_ENABLE: u64 = 1 << 10;

// SAFETY: vectors 32..48 are free and match the IDT layout in `traps`.
static PICS: Mutex<ChainedPics> =
    Mutex::new(unsafe { ChainedPics::new_contiguous(FIRST_VECTOR) });

/// Remaps the PICs away from the exception vectors and unmasks only the lines
/// CLOS has drivers for.
///
/// # Safety
///
/// Must run once with interrupts disabled and the IDT loaded.
pub unsafe fn init() {
    // CPUID is no help here: it stops reporting the APIC once it is disabled,
    // and in QEMU it stays that way after a restart that enables it again.
    let mut apic_base = Msr::new(IA32_APIC_BASE);
    // SAFETY: every x86_64 CPU has this register. Nothing in CLOS uses the APIC,
    // and clearing both bits at once is the documented way to disable it from
    // either mode.
    unsafe {
        let value = apic_base.read();
        if value & APIC_GLOBAL_ENABLE != 0 {
            apic_base.write(value & !(APIC_GLOBAL_ENABLE | APIC_X2APIC_ENABLE));
        }
    }
    let mut pics = PICS.lock();
    // SAFETY: forwarded from this function's contract.
    unsafe {
        pics.initialize();
        pics.write_masks(!((1 << IRQ_TIMER) | (1 << IRQ_KEYBOARD)), 0xff);
    }
}

/// Acknowledges an interrupt.
pub fn end_of_interrupt(line: u8) {
    // SAFETY: called from the handler of the interrupt being acknowledged.
    unsafe { PICS.lock().notify_end_of_interrupt(FIRST_VECTOR + line) };
}

/// Lines 7 and 15 can fire without a cause when a request goes away too early.
/// Real interrupts have their bit set in the in-service register.
pub fn is_spurious(line: u8) -> bool {
    const READ_IN_SERVICE: u8 = 0x0b;
    let command_port = match line {
        7 => 0x20,
        15 => 0xa0,
        _ => return false,
    };
    let mut command = Port::<u8>::new(command_port);
    // SAFETY: OCW3 only selects which register the next read returns.
    let in_service = unsafe {
        command.write(READ_IN_SERVICE);
        command.read()
    };
    if in_service & 0x80 != 0 {
        return false;
    }
    if line == 15 {
        // The primary controller did see a real cascade interrupt.
        // SAFETY: acknowledges only the cascade line.
        unsafe { PICS.lock().notify_end_of_interrupt(FIRST_VECTOR + 2) };
    }
    true
}
