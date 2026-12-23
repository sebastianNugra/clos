//! The memory of one program: its own address space and the frames in it.

use alloc::vec::Vec;

use clos_abi::Error;
use clos_core::paging::{
    Access, Cache, MapError, PAGE_SIZE, PageTables, TableMemory, split_at_pages,
};
use clos_core::syscall::ProgramMemory;

use super::paging::{self, DirectMap};
use super::{frames, physical_to_virtual};

/// An address space whose upper half is the kernel's. All of its memory, page
/// tables included, is returned when it is dropped.
pub struct AddressSpace {
    tables: PageTables,
    frames: Vec<u64>,
}

impl AddressSpace {
    pub fn new() -> Result<Self, MapError> {
        let mut frames = Vec::new();
        match paging::kernel().new_with_same_kernel(&mut Owned(&mut frames)) {
            Ok(tables) => Ok(Self { tables, frames }),
            Err(error) => {
                release(&mut frames);
                Err(error)
            }
        }
    }

    pub fn tables(&self) -> PageTables {
        self.tables
    }

    /// Number of frames in use.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Gives the program `size` bytes of zeros at `address`, rounded to whole
    /// pages, with a copy of `data` at the start.
    pub fn add(
        &mut self,
        address: u64,
        size: u64,
        data: &[u8],
        access: Access,
    ) -> Result<(), MapError> {
        let start = address / PAGE_SIZE * PAGE_SIZE;
        let end = address
            .checked_add(size)
            .and_then(|end| end.checked_next_multiple_of(PAGE_SIZE))
            .ok_or(MapError::WrongHalf)?;
        for page in (start..end).step_by(PAGE_SIZE as usize) {
            let mut memory = Owned(&mut self.frames);
            let frame = memory.allocate().ok_or(MapError::OutOfMemory)?;
            self.tables.map(
                &mut memory,
                page,
                frame,
                PAGE_SIZE,
                access.for_programs(),
                Cache::WriteBack,
            )?;
        }
        self.copy_in(address, data);
        Ok(())
    }

    /// Copies to memory of the program, even where the program cannot write.
    ///
    /// # Panics
    ///
    /// If it does not have all of that memory.
    fn copy_in(&mut self, address: u64, data: &[u8]) {
        let mut rest = data;
        for (address, length) in split_at_pages(address, data.len()) {
            let (part, after) = rest.split_at(length);
            let target = physical_to_virtual(self.physical(address)) as *mut u8;
            // SAFETY: the frame belongs to this address space and the part does
            // not leave it. No program runs now, and the kernel keeps no
            // references into this memory.
            unsafe { target.copy_from_nonoverlapping(part.as_ptr(), length) };
            rest = after;
        }
    }

    /// Where memory of the program is. Everything mapped in the lower half came
    /// from [`add`](Self::add).
    fn physical(&self, address: u64) -> u64 {
        self.tables
            .translate(&DirectMap, address)
            .filter(|mapping| mapping.access.user)
            .expect("the program does not have this memory")
            .physical
    }
}

/// The kernel never uses the addresses of a program directly. It looks them up in
/// the tables of the program and copies through the direct map.
impl ProgramMemory for AddressSpace {
    fn read(&self, address: u64, buffer: &mut [u8]) -> Result<(), Error> {
        let length = buffer.len() as u64;
        if !self
            .tables
            .program_may_access(&DirectMap, address, length, false)
        {
            return Err(Error::BadAddress);
        }
        let mut rest = buffer;
        // An empty range can have any address, but it does not give any parts.
        for (address, length) in split_at_pages(address, length as usize) {
            let (part, after) = rest.split_at_mut(length);
            let source = physical_to_virtual(self.physical(address)) as *const u8;
            // SAFETY: as in `copy_in`.
            unsafe { source.copy_to_nonoverlapping(part.as_mut_ptr(), length) };
            rest = after;
        }
        Ok(())
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Error> {
        let length = data.len() as u64;
        if !self
            .tables
            .program_may_access(&DirectMap, address, length, true)
        {
            return Err(Error::BadAddress);
        }
        self.copy_in(address, data);
        Ok(())
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // The tables are never active outside of `arch::user::run`, which borrows
        // the program, so the CPU does not use them any more.
        release(&mut self.frames);
    }
}

fn release(frames: &mut Vec<u64>) {
    for frame in frames.drain(..) {
        frames::free(frame).expect("a frame of a program was not in use");
    }
}

/// Page tables whose frames are written down, to return them later.
struct Owned<'a>(&'a mut Vec<u64>);

impl TableMemory for Owned<'_> {
    fn allocate(&mut self) -> Option<u64> {
        let frame = frames::allocate_zeroed()?;
        self.0.push(frame);
        Some(frame)
    }

    fn read(&self, table: u64, index: usize) -> u64 {
        DirectMap.read(table, index)
    }

    fn write(&mut self, table: u64, index: usize, entry: u64) {
        DirectMap.write(table, index, entry);
    }
}
