//! Memory allocation for programs. The memory is part of the program's data, so
//! a program that needs none does not have to declare it.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::ptr::{self, NonNull};

use linked_list_allocator::Heap;

#[repr(C, align(16))]
pub struct ProgramHeap<const SIZE: usize> {
    memory: UnsafeCell<[MaybeUninit<u8>; SIZE]>,
    heap: UnsafeCell<Option<Heap>>,
}

// SAFETY: a program has a single thread, and nothing interrupts it.
unsafe impl<const SIZE: usize> Sync for ProgramHeap<SIZE> {}

impl<const SIZE: usize> ProgramHeap<SIZE> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self {
            memory: UnsafeCell::new([MaybeUninit::uninit(); SIZE]),
            heap: UnsafeCell::new(None),
        }
    }

    /// # Safety
    ///
    /// The result must be gone before the next call.
    #[allow(clippy::mut_from_ref)]
    unsafe fn heap(&self) -> &mut Heap {
        // SAFETY: forwarded from this function's contract.
        let heap = unsafe { &mut *self.heap.get() };
        // SAFETY: the memory is used by this heap only, for as long as the
        // program runs, because the allocator is a static.
        heap.get_or_insert_with(|| unsafe { Heap::new(self.memory.get().cast(), SIZE) })
    }
}

// SAFETY: `Heap` returns blocks that satisfy the layout and never overlap.
unsafe impl<const SIZE: usize> GlobalAlloc for ProgramHeap<SIZE> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the reference ends with this statement.
        unsafe { self.heap() }
            .allocate_first_fit(layout)
            .map_or(ptr::null_mut(), NonNull::as_ptr)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if let Some(pointer) = NonNull::new(pointer) {
            // SAFETY: the caller guarantees that the block came from `alloc`
            // with this layout, and the reference ends with this statement.
            unsafe { self.heap().deallocate(pointer, layout) };
        }
    }
}
