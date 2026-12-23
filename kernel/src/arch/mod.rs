//! x86_64 specifics. The rest of the kernel only uses the items exported here.

pub mod cpu;
pub mod entry;
pub mod gdt;
pub mod pic;
pub mod power;
pub mod timer;
pub mod traps;
pub mod user;

/// Prepares the CPU: descriptor tables, exception handlers, interrupt
/// controller and timer. Interrupts stay disabled until [`enable_interrupts`].
///
/// # Safety
///
/// Must be called exactly once, early, on the boot CPU with interrupts disabled.
pub unsafe fn init() {
    // SAFETY: forwarded from this function's contract; the order matters because
    // the IDT refers to the TSS stacks and the PIC needs the IDT to be loaded.
    unsafe {
        gdt::init();
        traps::init();
        pic::init();
        timer::init();
    }
}

pub fn enable_interrupts() {
    x86_64::instructions::interrupts::enable();
}

/// Runs `f` with interrupts disabled and restores the previous state.
pub fn without_interrupts<R>(f: impl FnOnce() -> R) -> R {
    x86_64::instructions::interrupts::without_interrupts(f)
}

/// Sleeps until the next interrupt, unless `has_work` says there is work left.
///
/// The check runs with interrupts disabled, so an interrupt that arrives right
/// after it still wakes the CPU up.
pub fn wait_for_interrupt(has_work: impl FnOnce() -> bool) {
    use x86_64::instructions::interrupts;
    interrupts::disable();
    if has_work() {
        interrupts::enable();
    } else {
        interrupts::enable_and_hlt();
    }
}

/// Stops this CPU for good.
pub fn halt_forever() -> ! {
    loop {
        x86_64::instructions::interrupts::disable();
        x86_64::instructions::hlt();
    }
}
