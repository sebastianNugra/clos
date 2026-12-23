//! Kernel entry point and the kernel's own boot stack.

use core::arch::naked_asm;
use core::cell::UnsafeCell;

pub const PAGE_SIZE: usize = 4096;
const STACK_SIZE: usize = 256 * 1024;

/// The stack plus one page below it that gets unmapped, so an overflow faults
/// instead of silently overwriting other kernel data.
#[repr(C, align(4096))]
pub struct GuardedStack {
    guard: UnsafeCell<[u8; PAGE_SIZE]>,
    stack: UnsafeCell<[u8; STACK_SIZE]>,
}

// SAFETY: only the CPU uses the memory, through its stack pointer.
unsafe impl Sync for GuardedStack {}

static BOOT_STACK: GuardedStack = GuardedStack {
    guard: UnsafeCell::new([0; PAGE_SIZE]),
    stack: UnsafeCell::new([0; STACK_SIZE]),
};

/// Address of the page that must never be mapped once memory is set up.
pub fn guard_page() -> u64 {
    BOOT_STACK.guard.get() as u64
}

/// Whether an access to `address` means that the kernel stack overflowed.
pub fn is_stack_overflow(address: u64) -> bool {
    (guard_page()..guard_page() + PAGE_SIZE as u64).contains(&address)
}

/// First instruction of CLOS. Leaves the bootloader's stack for our own and
/// starts with a clean frame pointer so that backtraces end here.
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn _start() -> ! {
    naked_asm!(
        "lea rsp, [rip + {stack} + {size}]",
        "xor ebp, ebp",
        "call {main}",
        "ud2",
        stack = sym BOOT_STACK,
        size = const PAGE_SIZE + STACK_SIZE,
        main = sym crate::kernel_main,
    )
}
