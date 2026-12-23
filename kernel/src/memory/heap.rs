//! Kernel heap: a first-fit allocator over one block of physical memory.

use core::alloc::{GlobalAlloc, Layout};
use core::ptr::{self, NonNull};

use linked_list_allocator::Heap;
use spin::Mutex;

use super::{frames, physical_to_virtual};
use crate::arch;

struct KernelHeap(Mutex<Heap>);

#[global_allocator]
static HEAP: KernelHeap = KernelHeap(Mutex::new(Heap::empty()));

// SAFETY: `Heap` returns blocks that satisfy the layout and never overlap. The
// lock, taken with interrupts disabled, serialises every access.
unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        arch::without_interrupts(|| {
            self.0
                .lock()
                .allocate_first_fit(layout)
                .map_or(ptr::null_mut(), NonNull::as_ptr)
        })
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        let Some(pointer) = NonNull::new(pointer) else {
            return;
        };
        arch::without_interrupts(|| {
            // SAFETY: the caller guarantees `pointer` came from `alloc` with
            // this same layout.
            unsafe { self.0.lock().deallocate(pointer, layout) }
        });
    }
}

/// Usage of the kernel heap, in bytes.
#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub size: usize,
    pub used: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

/// Gives the heap `size` bytes of physical memory.
///
/// # Safety
///
/// Must run once, before the first allocation.
pub unsafe fn init(size: usize) -> Result<(), OutOfMemory> {
    let base = frames::allocate_contiguous(size as u64).ok_or(OutOfMemory)?;
    // SAFETY: the frames were just allocated, so nobody else uses them, they are
    // mapped read-write in the direct map and they are never freed.
    unsafe {
        HEAP.0
            .lock()
            .init(physical_to_virtual(base) as *mut u8, size);
    }
    Ok(())
}

pub fn stats() -> Stats {
    arch::without_interrupts(|| {
        let heap = HEAP.0.lock();
        Stats {
            size: heap.size(),
            used: heap.used(),
        }
    })
}
