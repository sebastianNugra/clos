//! Memory shared with devices: their registers, and buffers that they access.

use core::ptr::NonNull;
use core::sync::atomic::{AtomicU64, Ordering};

use clos_core::paging::PAGE_SIZE;

use super::{frames, paging, physical_to_virtual};
use crate::boot::{self, limine::MemoryKind};

/// Where registers are mapped. The area shares its top level entry with the
/// kernel stacks, so every address space sees it.
pub const BASE: u64 = 0xffff_ff40_0000_0000;
pub const SIZE: u64 = 64 * 1024 * 1024;

static NEXT: AtomicU64 = AtomicU64::new(BASE);

/// Maps the registers at a physical address.
///
/// # Panics
///
/// If the range is not free for devices: the address comes from a device, and
/// mapping memory of the kernel instead would break every protection.
pub fn map_registers(physical: u64, size: usize) -> NonNull<u8> {
    let first = physical / PAGE_SIZE * PAGE_SIZE;
    let end = physical
        .checked_add(size as u64)
        .and_then(|end| end.checked_next_multiple_of(PAGE_SIZE))
        .expect("the registers of a device lie outside of the address space");
    let is_memory = boot::memory_map().any(|region| {
        !matches!(region.kind, MemoryKind::Reserved) && region.base < end && first < region.end()
    });
    assert!(!is_memory, "a device claims that memory is its registers");

    let length = end - first;
    let start = NEXT.fetch_add(length, Ordering::Relaxed);
    assert!(start + length <= BASE + SIZE, "no room for more registers");
    for offset in (0..length).step_by(PAGE_SIZE as usize) {
        paging::map_device_page(start + offset, first + offset)
            .expect("the registers of a device cannot be mapped");
    }
    NonNull::new((start + physical - first) as *mut u8).expect("the area is not at zero")
}

/// Takes whole pages of consecutive memory filled with zeros, and returns their
/// physical and virtual address.
pub fn allocate(pages: usize) -> Option<(u64, NonNull<u8>)> {
    let length = pages as u64 * PAGE_SIZE;
    let physical = frames::allocate_contiguous(length)?;
    let pointer = NonNull::new(physical_to_virtual(physical) as *mut u8)?;
    // SAFETY: the memory was just allocated for the caller, and all of it is
    // mapped and writable in the direct map.
    unsafe { pointer.write_bytes(0, length as usize) };
    Some((physical, pointer))
}

/// Returns memory from [`allocate`]. No device may use it any more.
pub fn free(physical: u64, pages: usize) {
    for page in 0..pages as u64 {
        frames::free(physical + page * PAGE_SIZE).expect("memory of a device was not in use");
    }
}

/// Physical address of a buffer of the kernel.
///
/// # Panics
///
/// If the buffer is not one consecutive range for the device.
pub fn physical_address(address: u64, length: usize) -> u64 {
    let translate = |address| {
        paging::translate(address)
            .expect("a buffer for a device is not mapped")
            .physical
    };
    let physical = translate(address);
    let last = address + (length as u64).saturating_sub(1);
    let mut page = (address / PAGE_SIZE + 1) * PAGE_SIZE;
    while page <= last {
        let expected = physical + (page - address);
        assert_eq!(
            translate(page),
            expected,
            "a buffer for a device is in pieces"
        );
        page += PAGE_SIZE;
    }
    physical
}
