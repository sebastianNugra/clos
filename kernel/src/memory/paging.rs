//! Hardening of the page tables inherited from the bootloader.
//!
//! CLOS keeps Limine's address space (see docs/architecture) and tightens it:
//! the direct map becomes non-executable and the page below the kernel stack is
//! unmapped. [`check`] verifies the result by walking the live tables.

use x86_64::VirtAddr;
use x86_64::registers::control::{Cr3, Cr4, Cr4Flags};
use x86_64::structures::paging::mapper::{Mapper, UnmapError};
use x86_64::structures::paging::{
    OffsetPageTable, Page, PageTable, PageTableFlags, Size4KiB, page_table::PageTableEntry,
};

use super::physical_to_virtual;
use crate::arch::entry;

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __kernel_end: u8;
}

/// Combined permissions of a mapping, over every level of the page tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub writable: bool,
    pub executable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagingError {
    FiveLevelPaging,
    GuardPage,
}

/// Virtual address of a page table.
fn table_pointer(entry_address: u64) -> *mut PageTable {
    physical_to_virtual(entry_address) as *mut PageTable
}

/// Applies the hardening.
///
/// # Safety
///
/// Must run once, on the boot CPU, before interrupts are enabled.
pub unsafe fn harden() -> Result<(), PagingError> {
    if Cr4::read().contains(Cr4Flags::L5_PAGING) {
        return Err(PagingError::FiveLevelPaging);
    }
    let root = table_pointer(Cr3::read().0.start_address().as_u64());
    // SAFETY: CR3 points to the active level 4 table, which is mapped in the
    // direct map, and no other reference to it exists at this point.
    let table = unsafe { &mut *root };

    // The no-execute bit of an upper-level entry covers everything below it, so
    // one bit per level 4 entry is enough for the whole direct map. The kernel
    // image lives in the last entry and keeps its per-segment permissions.
    let kernel_index = VirtAddr::from_ptr(&raw const __text_start).p4_index();
    let first = VirtAddr::new(physical_to_virtual(0)).p4_index();
    for index in usize::from(first)..usize::from(kernel_index) {
        let entry: &mut PageTableEntry = &mut table[index];
        if entry.flags().contains(PageTableFlags::PRESENT) {
            entry.set_flags(entry.flags() | PageTableFlags::NO_EXECUTE);
        }
    }

    // SAFETY: all page tables are reachable through the direct map.
    let mut mapper = unsafe { OffsetPageTable::new(table, VirtAddr::new(physical_to_virtual(0))) };
    let guard = Page::<Size4KiB>::containing_address(VirtAddr::new(entry::guard_page()));
    match mapper.unmap(guard) {
        Ok((_, flush)) => flush.flush(),
        Err(UnmapError::PageNotMapped) => {}
        Err(_) => return Err(PagingError::GuardPage),
    }
    x86_64::instructions::tlb::flush_all();
    Ok(())
}

/// Permissions of the page that contains `address`, or `None` if unmapped.
pub fn access(address: u64) -> Option<Access> {
    let address = VirtAddr::new(address);
    let indices = [
        address.p4_index(),
        address.p3_index(),
        address.p2_index(),
        address.p1_index(),
    ];
    let mut table = table_pointer(Cr3::read().0.start_address().as_u64()).cast_const();
    let mut access = Access {
        writable: true,
        executable: true,
    };
    for (level, index) in indices.into_iter().enumerate() {
        // SAFETY: `table` is a live page table reached from CR3 through the
        // direct map. The entry is copied, so no reference outlives this line.
        let entry = unsafe { (&(*table))[index].clone() };
        let flags = entry.flags();
        if !flags.contains(PageTableFlags::PRESENT) {
            return None;
        }
        access.writable &= flags.contains(PageTableFlags::WRITABLE);
        access.executable &= !flags.contains(PageTableFlags::NO_EXECUTE);
        let is_leaf = level == 3 || flags.contains(PageTableFlags::HUGE_PAGE);
        if is_leaf {
            return Some(access);
        }
        table = table_pointer(entry.addr().as_u64());
    }
    None
}

/// Verifies on the live page tables that no kernel memory is both writable and
/// executable, that constants are read-only and that the guard page is gone.
pub fn check() -> Result<(), &'static str> {
    let code = |a: Access| a.executable && !a.writable;
    let constants = |a: Access| !a.executable && !a.writable;
    let data = |a: Access| !a.executable && a.writable;
    check_range(&raw const __text_start, &raw const __text_end, code)
        .map_err(|()| "kernel code is writable")?;
    check_range(
        &raw const __rodata_start,
        &raw const __rodata_end,
        constants,
    )
    .map_err(|()| "kernel constants are writable or executable")?;
    if access(entry::guard_page()).is_some() {
        return Err("stack guard page is mapped");
    }
    let data_start = &raw const __data_start as u64;
    let data_end = &raw const __kernel_end as u64;
    for page in (data_start..data_end).step_by(entry::PAGE_SIZE) {
        if page != entry::guard_page() && !access(page).is_some_and(data) {
            return Err("kernel data is executable or read-only");
        }
    }
    // Page tables live in the direct map, so the root table is a good sample.
    let root = physical_to_virtual(Cr3::read().0.start_address().as_u64());
    if !access(root).is_some_and(data) {
        return Err("direct map is executable");
    }
    Ok(())
}

fn check_range(start: *const u8, end: *const u8, ok: impl Fn(Access) -> bool) -> Result<(), ()> {
    let pages = (start as u64..end as u64).step_by(entry::PAGE_SIZE);
    for page in pages {
        if !access(page).is_some_and(&ok) {
            return Err(());
        }
    }
    Ok(())
}
