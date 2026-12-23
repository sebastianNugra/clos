//! The CLOS kernel.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

extern crate alloc;

mod arch;
mod boot;
mod display;
mod drivers;
mod memory;
mod panic;
mod serial;

use boot::BootInfo;

/// Called by the entry stub on the kernel's own stack.
extern "C" fn kernel_main() -> ! {
    serial::init();
    log!("boot", "CLOS {} is starting", env!("CARGO_PKG_VERSION"));

    let info = match BootInfo::collect() {
        Ok(info) => info,
        Err(error) => panic!("unusable boot information: {error:?}"),
    };
    log!(
        "boot",
        "loaded by {} {} from {}",
        info.bootloader_name,
        info.bootloader_version,
        info.firmware.name()
    );

    // SAFETY: first and only call, with interrupts disabled since boot.
    unsafe { arch::init() };
    log!("cpu", "{}", arch::cpu::brand().as_str());

    memory::set_direct_map(info.hhdm_offset);
    for region in boot::memory_map() {
        log!(
            "memory",
            "{:#014x}..{:#014x} {}",
            region.base,
            region.end(),
            region.kind.name()
        );
    }
    // SAFETY: each of these runs once, in the order they document.
    unsafe {
        let stats = memory::frames::init().expect("no usable memory");
        log!("memory", "{} KiB available", stats.available / 1024);
        memory::paging::harden().expect("cannot harden the page tables");
        memory::heap::init(32 * 1024 * 1024).expect("not enough memory for the heap");
    }
    log!("memory", "page permissions: {:?}", memory::paging::check());
    log!("power", "{:?}", arch::power::init(info.rsdp));
    log!("input", "keyboard: {:?}", drivers::keyboard::init());

    arch::enable_interrupts();
    x86_64::instructions::interrupts::int3();
    arch::timer::sleep_ms(100);
    log!(
        "check",
        "breakpoints={} spurious={}",
        arch::traps::breakpoint_count(),
        arch::traps::spurious_count()
    );
    log!("boot", "milestone 1 reached");
    arch::power::shut_down();
    log!("boot", "still running after shutdown");
    arch::halt_forever()
}
