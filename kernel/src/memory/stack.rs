//! The kernel stack that interrupts and system calls of a program run on.
//!
//! There is one program at a time, so there is one place for its stack. The page
//! below it is never mapped: an overflow faults instead of corrupting memory.

use core::sync::atomic::{AtomicBool, Ordering};

use clos_core::paging::PAGE_SIZE;

use super::{frames, paging};

/// Start of the area, far away from the direct map and the kernel image.
pub const BASE: u64 = 0xffff_ff00_0000_0000;
const PAGES: u64 = 4;
/// Size of the area, including the guard page.
pub const SIZE: u64 = (PAGES + 1) * PAGE_SIZE;

static TAKEN: AtomicBool = AtomicBool::new(false);

/// Whether `address` lies in the page that catches overflows.
pub fn is_guard(address: u64) -> bool {
    (BASE..BASE + PAGE_SIZE).contains(&address)
}

/// A mapped stack. Its memory is returned when it is dropped.
pub struct KernelStack(());

impl KernelStack {
    /// Returns `None` without free memory, or while there is another one.
    pub fn new() -> Option<Self> {
        if TAKEN.swap(true, Ordering::Relaxed) {
            return None;
        }
        // From here on, dropping it cleans up whatever was mapped.
        let stack = Self(());
        for page in Self::pages() {
            let frame = frames::allocate_zeroed()?;
            if paging::map_kernel_page(page, frame).is_err() {
                let _ = frames::free(frame);
                return None;
            }
        }
        Some(stack)
    }

    /// The address that the stack grows down from.
    pub fn top(&self) -> u64 {
        BASE + SIZE
    }

    fn pages() -> impl Iterator<Item = u64> {
        (1..=PAGES).map(|page| BASE + page * PAGE_SIZE)
    }
}

impl Drop for KernelStack {
    fn drop(&mut self) {
        for page in Self::pages() {
            if let Some(frame) = paging::unmap_kernel_page(page) {
                frames::free(frame).expect("a stack page was not in use");
            }
        }
        TAKEN.store(false, Ordering::Relaxed);
    }
}
