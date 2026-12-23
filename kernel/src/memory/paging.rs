//! The kernel's own page tables.
//!
//! [`init`] replaces the address space of the bootloader. The kernel lives in
//! the upper half: its image, all physical memory (the direct map) and a place
//! for the kernel stack of the running program. The lower half stays empty here
//! and belongs to programs in their own address spaces, see [`super::program`].
//!
//! [`check`] verifies the result by walking the live tables.

use clos_core::paging::{
    Access, Cache, KERNEL_START, MapError, Mapping, PAGE_SIZE, PageTables, TableMemory,
};
use spin::Mutex;
use x86_64::PhysAddr;
use x86_64::VirtAddr;
use x86_64::registers::control::{Cr3, Cr3Flags, Cr4, Cr4Flags};
use x86_64::registers::model_specific::{Efer, EferFlags};
use x86_64::structures::paging::PhysFrame;

use super::device;
use super::{frames, physical_to_virtual, stack};
use crate::arch::entry;
use crate::boot::{self, limine::MemoryKind};

unsafe extern "C" {
    static __kernel_start: u8;
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __kernel_end: u8;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagingError {
    FiveLevelPaging,
    NoExecuteProtection,
    KernelImage,
    Map(MapError),
}

impl From<MapError> for PagingError {
    fn from(error: MapError) -> Self {
        Self::Map(error)
    }
}

/// Page tables in physical memory, reached through the direct map.
pub struct DirectMap;

impl TableMemory for DirectMap {
    fn allocate(&mut self) -> Option<u64> {
        frames::allocate_zeroed()
    }

    fn read(&self, table: u64, index: usize) -> u64 {
        assert!(index < 512);
        // SAFETY: `table` is the root of an address space or was read from an
        // entry of one, so it is a table, which the direct map contains.
        unsafe {
            (physical_to_virtual(table) as *const u64)
                .add(index)
                .read_volatile()
        }
    }

    fn write(&mut self, table: u64, index: usize, entry: u64) {
        assert!(index < 512);
        // SAFETY: as above, and only tables made by CLOS are written to. Those
        // are frames that belong to them and nobody holds a reference into.
        unsafe {
            (physical_to_virtual(table) as *mut u64)
                .add(index)
                .write_volatile(entry);
        }
    }
}

/// The kernel's address space, once it is active.
static KERNEL: Mutex<Option<PageTables>> = Mutex::new(None);

/// Tables of the kernel. Their upper half is part of every address space.
pub fn kernel() -> PageTables {
    KERNEL.lock().expect("the kernel has no page tables yet")
}

/// Tables that the CPU uses right now.
fn active() -> PageTables {
    PageTables::at(Cr3::read().0.start_address().as_u64())
}

/// Makes the CPU use other tables.
///
/// # Safety
///
/// Their upper half must be the one of the kernel's tables, and nothing may
/// rely on the lower half of the current ones.
pub unsafe fn activate(tables: PageTables) {
    let frame = PhysFrame::containing_address(PhysAddr::new(tables.root()));
    // SAFETY: forwarded from this function's contract. Writing the register also
    // flushes the TLB completely, because CLOS does not use global pages.
    unsafe { Cr3::write(frame, Cr3Flags::empty()) };
}

/// Builds the kernel's address space and switches to it.
///
/// # Safety
///
/// Must run once, on the boot CPU, before interrupts are enabled, with the frame
/// allocator ready and no references into the lower half.
pub unsafe fn init() -> Result<(), PagingError> {
    if Cr4::read().contains(Cr4Flags::L5_PAGING) {
        return Err(PagingError::FiveLevelPaging);
    }
    if !Efer::read().contains(EferFlags::NO_EXECUTE_ENABLE) {
        return Err(PagingError::NoExecuteProtection);
    }
    let tables = PageTables::new(&mut DirectMap)?;
    map_image(&active(), &tables)?;
    map_physical_memory(&tables)?;
    tables.reserve(&mut DirectMap, stack::BASE, stack::SIZE)?;
    tables.reserve(&mut DirectMap, device::BASE, device::SIZE)?;
    // SAFETY: the new tables contain the running code, its stack, the direct map
    // at the same address as before and every device that the kernel uses.
    unsafe { activate(tables) };
    *KERNEL.lock() = Some(tables);
    Ok(())
}

/// Maps each segment of the kernel with the least access that it needs, and
/// leaves out the page below the stack.
fn map_image(bootloader: &PageTables, tables: &PageTables) -> Result<(), PagingError> {
    let segments = [
        // The bootloader wrote its answers here. From now on they are constant.
        (
            &raw const __kernel_start,
            &raw const __text_start,
            Access::READ,
        ),
        (
            &raw const __text_start,
            &raw const __text_end,
            Access::EXECUTE,
        ),
        (
            &raw const __rodata_start,
            &raw const __rodata_end,
            Access::READ,
        ),
        (
            &raw const __data_start,
            &raw const __kernel_end,
            Access::WRITE,
        ),
    ];
    for (start, end, access) in segments {
        for page in (start as u64..end as u64).step_by(PAGE_SIZE as usize) {
            if page == entry::guard_page() {
                continue;
            }
            let physical = bootloader
                .translate(&DirectMap, page)
                .ok_or(PagingError::KernelImage)?
                .physical;
            tables.map(
                &mut DirectMap,
                page,
                physical,
                PAGE_SIZE,
                access,
                Cache::WriteBack,
            )?;
        }
    }
    Ok(())
}

/// Builds the direct map. Only memory that the kernel writes to is writable
/// there. In particular, the kernel image is not, so its code has no writable
/// alias, and neither are the programs loaded by the bootloader.
fn map_physical_memory(tables: &PageTables) -> Result<(), PagingError> {
    for region in boot::memory_map() {
        let (access, cache) = match region.kind {
            MemoryKind::Usable => (Access::WRITE, Cache::WriteBack),
            MemoryKind::Framebuffer => (Access::WRITE, Cache::WriteCombining),
            MemoryKind::BootloaderReclaimable
            | MemoryKind::Kernel
            | MemoryKind::AcpiReclaimable
            | MemoryKind::AcpiNvs
            | MemoryKind::ReservedMapped => (Access::READ, Cache::WriteBack),
            MemoryKind::Reserved | MemoryKind::Bad | MemoryKind::Unknown(_) => continue,
        };
        let start = region.base / PAGE_SIZE * PAGE_SIZE;
        let length = region.end().next_multiple_of(PAGE_SIZE) - start;
        let address = physical_to_virtual(start);
        let result = tables.map(&mut DirectMap, address, start, length, access, cache);
        match result {
            // Regions with firmware tables may share pages with others. The
            // first mapping wins, because any of them allows reading.
            Err(MapError::AlreadyMapped) if access == Access::READ => {
                for offset in (0..length).step_by(PAGE_SIZE as usize) {
                    let (address, physical) = (address + offset, start + offset);
                    if tables.translate(&DirectMap, address).is_none() {
                        tables.map(&mut DirectMap, address, physical, PAGE_SIZE, access, cache)?;
                    }
                }
            }
            result => result?,
        }
    }
    Ok(())
}

/// Changes the kernel's half, which every address space shares.
pub fn map_kernel_page(address: u64, physical: u64) -> Result<(), MapError> {
    kernel().map(
        &mut DirectMap,
        address,
        physical,
        PAGE_SIZE,
        Access::WRITE,
        Cache::WriteBack,
    )
}

/// Maps registers of a device for the kernel. They stay mapped for good.
pub fn map_device_page(address: u64, physical: u64) -> Result<(), MapError> {
    kernel().map(
        &mut DirectMap,
        address,
        physical,
        PAGE_SIZE,
        Access::WRITE,
        Cache::Uncached,
    )
}

/// Undoes [`map_kernel_page`] and returns the frame.
pub fn unmap_kernel_page(address: u64) -> Option<u64> {
    let frame = kernel().unmap(&mut DirectMap, address)?;
    x86_64::instructions::tlb::flush(VirtAddr::new(address));
    Some(frame)
}

/// What the active tables say about an address.
pub fn translate(address: u64) -> Option<Mapping> {
    active().translate(&DirectMap, address)
}

/// Verifies on the live page tables that every segment has the access it should
/// have, and that the address space as a whole follows the rules in
/// docs/architecture/overview.md.
pub fn check() -> Result<(), &'static str> {
    let tables = active();
    if tables != kernel() {
        return Err("the kernel does not use its own page tables");
    }
    let range = |start: *const u8, end: *const u8| start as u64..end as u64;
    let requests = range(&raw const __kernel_start, &raw const __text_start);
    let text = range(&raw const __text_start, &raw const __text_end);
    let constants = range(&raw const __rodata_start, &raw const __rodata_end);
    let data = range(&raw const __data_start, &raw const __kernel_end);
    for (range, access, problem) in [
        (requests, Access::READ, "the boot data can be changed"),
        (text.clone(), Access::EXECUTE, "kernel code can be changed"),
        (
            constants.clone(),
            Access::READ,
            "constants can be changed or run",
        ),
        (data, Access::WRITE, "kernel data can be run or not changed"),
    ] {
        for page in range.step_by(PAGE_SIZE as usize) {
            let found = translate(page).map(|mapping| mapping.access);
            if page == entry::guard_page() {
                if found.is_some() {
                    return Err("the stack guard page is mapped");
                }
            } else if found != Some(access) {
                return Err(problem);
            }
        }
    }

    // The bootloader loads the image as one piece of physical memory.
    let protected = translate(text.start).ok_or("no kernel code")?.physical
        ..translate(constants.end - 1).ok_or("no constants")?.physical;
    let mut result = Ok(());
    tables.for_each_page(&DirectMap, &mut |page| {
        let Access {
            writable,
            executable,
            user,
        } = page.mapping.access;
        let start = page.mapping.physical;
        let overlaps = start <= protected.end && start + page.size > protected.start;
        let problem = if page.address < KERNEL_START || user {
            "programs can reach the kernel's address space"
        } else if writable && executable {
            "some memory is writable and executable"
        } else if writable && overlaps {
            "kernel code has a writable alias"
        } else {
            return;
        };
        result = Err(problem);
    });
    result
}
