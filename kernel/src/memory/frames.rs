//! Global physical frame allocator, built from the bootloader's memory map.

pub use clos_core::frames::FRAME_SIZE;
use clos_core::frames::{FrameBitmap, FreeError};
use spin::Mutex;

use super::physical_to_virtual;
use crate::arch;
use crate::boot::{self, limine::MemoryKind};

static FRAMES: Mutex<Option<FrameBitmap<'static>>> = Mutex::new(None);

/// Totals of the physical memory map and the allocator, in bytes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub managed: u64,
    pub available: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    NoUsableMemory,
}

/// Builds the allocator. Its bitmap lives in the first usable region that has
/// room for it.
///
/// Only regions marked usable are ever handed out. Bootloader memory is left
/// alone because the boot responses live there.
///
/// # Safety
///
/// Must run once, after `set_direct_map` and before anything else writes to
/// usable physical memory.
pub unsafe fn init() -> Result<Stats, InitError> {
    let usable = boot::memory_map().filter(|region| region.kind == MemoryKind::Usable);
    let end = usable
        .clone()
        .map(|region| region.end())
        .max()
        .ok_or(InitError::NoUsableMemory)?;
    let frame_count = (end / FRAME_SIZE) as usize;
    let words = FrameBitmap::storage_words(frame_count);
    let bytes = (words * size_of::<u64>()) as u64;

    // Frame 0 stays unused so that a zero physical address can mean "none".
    let storage_base = usable
        .clone()
        .map(|region| (region.base.max(FRAME_SIZE), region.end()))
        .find(|&(base, end)| end.saturating_sub(base) >= bytes)
        .map(|(base, _)| base)
        .ok_or(InitError::NoUsableMemory)?;
    // SAFETY: the range is usable RAM, mapped in the direct map, page-aligned
    // and not used by anyone else. It is reserved in the bitmap below.
    let storage = unsafe {
        core::slice::from_raw_parts_mut(physical_to_virtual(storage_base) as *mut u64, words)
    };

    let mut bitmap = FrameBitmap::new(storage, frame_count);
    for region in usable {
        let first = region.base.div_ceil(FRAME_SIZE).max(1);
        let last = region.end() / FRAME_SIZE;
        bitmap.add_range(first as usize, last.saturating_sub(first) as usize);
    }
    bitmap.reserve_range(
        (storage_base / FRAME_SIZE) as usize,
        bytes.div_ceil(FRAME_SIZE) as usize,
    );
    let stats = stats_of(&bitmap);
    *FRAMES.lock() = Some(bitmap);
    Ok(stats)
}

fn stats_of(bitmap: &FrameBitmap) -> Stats {
    Stats {
        managed: bitmap.total() as u64 * FRAME_SIZE,
        available: bitmap.available() as u64 * FRAME_SIZE,
    }
}

fn with<R>(f: impl FnOnce(&mut FrameBitmap<'static>) -> R) -> Option<R> {
    arch::without_interrupts(|| FRAMES.lock().as_mut().map(f))
}

pub fn stats() -> Stats {
    with(|bitmap| stats_of(bitmap)).unwrap_or_default()
}

/// Allocates one frame and returns its physical address.
pub fn allocate() -> Option<u64> {
    with(|bitmap| bitmap.allocate())?.map(|frame| frame as u64 * FRAME_SIZE)
}

/// Allocates one frame filled with zeros, so that nothing leaks from its last use.
pub fn allocate_zeroed() -> Option<u64> {
    let frame = allocate()?;
    // SAFETY: the frame was just allocated, so nobody else uses it, and usable
    // memory is mapped read-write in the direct map.
    unsafe {
        (physical_to_virtual(frame) as *mut u8).write_bytes(0, FRAME_SIZE as usize);
    }
    Some(frame)
}

/// Allocates physically contiguous memory of at least `bytes` bytes.
pub fn allocate_contiguous(bytes: u64) -> Option<u64> {
    let count = bytes.div_ceil(FRAME_SIZE) as usize;
    with(|bitmap| bitmap.allocate_contiguous(count))?.map(|frame| frame as u64 * FRAME_SIZE)
}

/// Returns a frame obtained from [`allocate`] or [`allocate_zeroed`].
pub fn free(address: u64) -> Result<(), FreeError> {
    with(|bitmap| bitmap.free((address / FRAME_SIZE) as usize))
        .unwrap_or(Err(FreeError::NotManaged))
}
