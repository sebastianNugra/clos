//! Physical memory, kernel heap and page-table hardening.

pub mod frames;
pub mod heap;
pub mod paging;

use spin::Once;

static HHDM_OFFSET: Once<u64> = Once::new();

/// Records where the bootloader mapped physical memory.
pub fn set_direct_map(offset: u64) {
    HHDM_OFFSET.call_once(|| offset);
}

/// Virtual address of a physical address in the direct map.
///
/// Only regions the bootloader maps there are valid: usable, bootloader,
/// kernel, framebuffer and firmware tables.
pub fn physical_to_virtual(address: u64) -> u64 {
    address + *HHDM_OFFSET.get().expect("direct map offset is not set yet")
}
