//! Last resort error reporting: serial log, screen, then a full stop.

use core::fmt;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::arch::traps::{self, TrapFrame};
use crate::arch::{self, entry};
use crate::memory::stack;
use crate::{display, serial};

/// Set once a panic starts, so a second fault cannot recurse forever.
static PANICKING: AtomicBool = AtomicBool::new(false);

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let message = info.message();
    match info.location() {
        Some(location) => die(
            "Kernel panic",
            format_args!("{message}"),
            format_args!("{}:{}", location.file(), location.line()),
        ),
        None => die("Kernel panic", format_args!("{message}"), format_args!("")),
    }
}

/// Reports a CPU exception that the kernel cannot recover from.
pub fn fatal_exception(frame: &TrapFrame, fault_address: Option<u64>) -> ! {
    let name = traps::exception_name(frame.vector);
    let details = format_args!(
        "error={:#x} rip={:#018x} rsp={:#018x} rflags={:#x}",
        frame.error_code, frame.rip, frame.rsp, frame.rflags
    );
    match fault_address {
        Some(address) if entry::is_stack_overflow(address) || stack::is_guard(address) => die(
            "Kernel stack overflow",
            format_args!("access to the guard page at {address:#018x}"),
            details,
        ),
        Some(address) => die(
            "CPU exception",
            format_args!(
                "{name} (vector {}) at address {address:#018x}",
                frame.vector
            ),
            details,
        ),
        None => die(
            "CPU exception",
            format_args!("{name} (vector {})", frame.vector),
            details,
        ),
    }
}

fn die(title: &str, message: fmt::Arguments, details: fmt::Arguments) -> ! {
    x86_64::instructions::interrupts::disable();
    if PANICKING.swap(true, Ordering::SeqCst) {
        // Reporting the first problem failed. Stop before making it worse.
        arch::halt_forever();
    }
    // SAFETY: interrupts are off, there is a single CPU and this never returns.
    unsafe {
        serial::write_emergency(format_args!(
            "\n*** {title}: {message}\n    {details}\n*** CLOS has been halted.\n"
        ));
        display::show_panic(title, message, details);
    }
    arch::halt_forever()
}
