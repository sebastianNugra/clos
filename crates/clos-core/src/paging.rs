//! Page tables of x86_64: how to build them and what they allow.
//!
//! This is only the logic. Tables are reached through [`TableMemory`], which the
//! kernel implements on physical memory and the tests on a plain vector.
//!
//! Two rules hold for everything that [`PageTables::map`] accepts: no page is
//! both writable and executable, and a page belongs to programs if and only if
//! it lies in the lower half of the address space.

pub const PAGE_SIZE: u64 = 4096;
pub const LARGE_PAGE_SIZE: u64 = 512 * PAGE_SIZE;

/// End of the lower half, which belongs to programs.
pub const USER_END: u64 = 0x0000_8000_0000_0000;
/// Start of the upper half, which belongs to the kernel.
pub const KERNEL_START: u64 = 0xffff_8000_0000_0000;

const ENTRIES: usize = 512;
const TOP_LEVEL: u32 = 4;

const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
const USER: u64 = 1 << 2;
const WRITE_THROUGH: u64 = 1 << 3;
const NO_CACHE: u64 = 1 << 4;
/// Marks a large page above level 1. At level 1 the same bit is `PAT`.
const LARGE: u64 = 1 << 7;
const PAT: u64 = 1 << 7;
const PAT_LARGE: u64 = 1 << 12;
const NO_EXECUTE: u64 = 1 << 63;
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;

/// Access to the memory that holds page tables, which are named by their
/// physical address.
pub trait TableMemory {
    /// Takes memory for one table, filled with zeros.
    fn allocate(&mut self) -> Option<u64>;
    fn read(&self, table: u64, index: usize) -> u64;
    fn write(&mut self, table: u64, index: usize, entry: u64);
}

/// What can be done with a page. Reading is always possible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub writable: bool,
    pub executable: bool,
    /// Whether programs have this access too, and not only the kernel.
    pub user: bool,
}

impl Access {
    pub const READ: Self = Self {
        writable: false,
        executable: false,
        user: false,
    };
    pub const WRITE: Self = Self {
        writable: true,
        ..Self::READ
    };
    pub const EXECUTE: Self = Self {
        executable: true,
        ..Self::READ
    };

    pub const fn for_programs(self) -> Self {
        Self { user: true, ..self }
    }
}

/// How the CPU caches a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cache {
    /// Regular memory, entry 0 of the page attribute table.
    WriteBack,
    /// Meant for the framebuffer: writes are collected and sent in bursts.
    /// It is entry 5 of the page attribute table, as Limine sets it up. In the
    /// table that a CPU starts with, that entry is slower but just as correct.
    WriteCombining,
    /// For the registers of devices: every access reaches the device, in order.
    /// It is entry 3 of the page attribute table, in every CPU.
    Uncached,
}

/// Where a virtual address leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub physical: u64,
    pub access: Access,
    pub cache: Cache,
}

/// A page, large or not, found by [`PageTables::for_each_page`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub address: u64,
    pub size: u64,
    pub mapping: Mapping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    OutOfMemory,
    /// The range is not made of whole pages.
    Unaligned,
    /// Kernel pages in the lower half, program pages in the upper one, or
    /// addresses that belong to neither.
    WrongHalf,
    WritableAndExecutable,
    /// There is something else at that address already.
    AlreadyMapped,
}

/// One address space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageTables {
    root: u64,
}

impl PageTables {
    /// Tables that already exist, for example those of the bootloader.
    pub const fn at(root: u64) -> Self {
        Self { root }
    }

    /// Creates an empty address space.
    pub fn new(memory: &mut impl TableMemory) -> Result<Self, MapError> {
        let root = memory.allocate().ok_or(MapError::OutOfMemory)?;
        Ok(Self { root })
    }

    /// Creates an address space with an empty lower half that shares the upper
    /// half with this one.
    ///
    /// Later changes are only visible in both if the top level entry that they
    /// need existed at this point. See [`reserve`](Self::reserve).
    pub fn new_with_same_kernel(&self, memory: &mut impl TableMemory) -> Result<Self, MapError> {
        let new = Self::new(memory)?;
        for index in ENTRIES / 2..ENTRIES {
            memory.write(new.root, index, memory.read(self.root, index));
        }
        Ok(new)
    }

    /// Physical address of the top level table.
    pub const fn root(&self) -> u64 {
        self.root
    }

    /// Maps consecutive physical memory, with large pages where they fit.
    ///
    /// Mapping a page again in exactly the same way is allowed. After an error,
    /// part of the range may be mapped.
    pub fn map(
        &self,
        memory: &mut impl TableMemory,
        address: u64,
        physical: u64,
        length: u64,
        access: Access,
        cache: Cache,
    ) -> Result<(), MapError> {
        check_range(address, length, access.user)?;
        if !physical.is_multiple_of(PAGE_SIZE) || physical.checked_add(length).is_none() {
            return Err(MapError::Unaligned);
        }
        if access.writable && access.executable {
            return Err(MapError::WritableAndExecutable);
        }
        let mut done = 0;
        while done < length {
            let (address, physical) = (address + done, physical + done);
            let large = (address | physical).is_multiple_of(LARGE_PAGE_SIZE)
                && length - done >= LARGE_PAGE_SIZE
                && !self.has_small_pages(memory, address);
            let mapping = Mapping {
                physical,
                access,
                cache,
            };
            match self.translate(memory, address) {
                Some(existing) if existing == mapping => {}
                Some(_) => return Err(MapError::AlreadyMapped),
                None => {
                    let level = if large { 2 } else { 1 };
                    let table = self.table(memory, address, level)?;
                    memory.write(table, index(address, level), encode(mapping, level));
                }
            }
            done += if large { LARGE_PAGE_SIZE } else { PAGE_SIZE };
        }
        Ok(())
    }

    /// Creates the tables for a range without mapping anything, so that mapping
    /// it later needs no memory and shows up in every address space.
    pub fn reserve(
        &self,
        memory: &mut impl TableMemory,
        address: u64,
        length: u64,
    ) -> Result<(), MapError> {
        check_range(address, length, address < USER_END)?;
        for offset in (0..length).step_by(PAGE_SIZE as usize) {
            self.table(memory, address + offset, 1)?;
        }
        Ok(())
    }

    /// Removes one small page and returns the physical memory it led to. The
    /// caller has to flush the address from the TLB.
    pub fn unmap(&self, memory: &mut impl TableMemory, address: u64) -> Option<u64> {
        if !self.has_small_pages(memory, address) {
            return None;
        }
        let mapping = self.translate(memory, address)?;
        let table = self.table(memory, address, 1).ok()?;
        memory.write(table, index(address, 1), 0);
        Some(mapping.physical & ADDRESS)
    }

    /// Looks an address up as the CPU does: a permission counts only if every
    /// level grants it.
    pub fn translate(&self, memory: &impl TableMemory, address: u64) -> Option<Mapping> {
        if (USER_END..KERNEL_START).contains(&address) {
            return None;
        }
        let mut table = self.root;
        let mut access = FULL_ACCESS;
        for level in (1..=TOP_LEVEL).rev() {
            let entry = memory.read(table, index(address, level));
            if entry & PRESENT == 0 {
                return None;
            }
            access = restrict(access, entry);
            if is_page(entry, level) {
                let mut mapping = decode(entry, level, access);
                mapping.physical += address % page_size(level);
                return Some(mapping);
            }
            table = entry & ADDRESS;
        }
        None
    }

    /// Whether a program may read, or also write, a whole range of addresses.
    /// An empty range is always fine, because nothing is accessed.
    pub fn program_may_access(
        &self,
        memory: &impl TableMemory,
        address: u64,
        length: u64,
        write: bool,
    ) -> bool {
        if length == 0 {
            return true;
        }
        let Some(last) = address.checked_add(length - 1) else {
            return false;
        };
        last < USER_END
            && (address / PAGE_SIZE..=last / PAGE_SIZE).all(|page| {
                self.translate(memory, page * PAGE_SIZE)
                    .is_some_and(|page| page.access.user && (page.access.writable || !write))
            })
    }

    /// Visits every mapped page in order.
    pub fn for_each_page(&self, memory: &impl TableMemory, visit: &mut impl FnMut(Page)) {
        visit_table(memory, self.root, TOP_LEVEL, 0, FULL_ACCESS, visit);
    }

    /// Whether the 2 MiB around `address` are already split into small pages.
    fn has_small_pages(&self, memory: &impl TableMemory, address: u64) -> bool {
        let mut table = self.root;
        for level in (2..=TOP_LEVEL).rev() {
            let entry = memory.read(table, index(address, level));
            if entry & PRESENT == 0 || is_page(entry, level) {
                return false;
            }
            table = entry & ADDRESS;
        }
        true
    }

    /// Finds the table of `level` for an address and creates what is missing.
    fn table(
        &self,
        memory: &mut impl TableMemory,
        address: u64,
        level: u32,
    ) -> Result<u64, MapError> {
        let mut table = self.root;
        for upper in (level + 1..=TOP_LEVEL).rev() {
            let entry = memory.read(table, index(address, upper));
            table = if entry & PRESENT == 0 {
                let new = memory.allocate().ok_or(MapError::OutOfMemory)?;
                // The page itself decides. Tables only separate the halves.
                let user = if address < USER_END { USER } else { 0 };
                let entry = new | PRESENT | WRITABLE | user;
                memory.write(table, index(address, upper), entry);
                new
            } else if is_page(entry, upper) {
                return Err(MapError::AlreadyMapped);
            } else {
                entry & ADDRESS
            };
        }
        Ok(table)
    }
}

/// Splits a range of addresses into parts that do not cross a page boundary.
/// The range must not go past the end of the address space.
pub fn split_at_pages(address: u64, length: usize) -> impl Iterator<Item = (u64, usize)> {
    let mut done = 0;
    core::iter::from_fn(move || {
        let start = address + done as u64;
        let until_boundary = (PAGE_SIZE - start % PAGE_SIZE) as usize;
        let part = until_boundary.min(length - done);
        done += part;
        (part > 0).then_some((start, part))
    })
}

const FULL_ACCESS: Access = Access {
    writable: true,
    executable: true,
    user: true,
};

fn check_range(address: u64, length: u64, user: bool) -> Result<(), MapError> {
    if !(address | length).is_multiple_of(PAGE_SIZE) {
        return Err(MapError::Unaligned);
    }
    let last = address
        .checked_add(length.saturating_sub(1))
        .ok_or(MapError::WrongHalf)?;
    let in_its_half = if user {
        last < USER_END
    } else {
        address >= KERNEL_START
    };
    in_its_half.then_some(()).ok_or(MapError::WrongHalf)
}

/// Position inside its table of the entry for `address`.
const fn index(address: u64, level: u32) -> usize {
    (address >> (12 + 9 * (level - 1))) as usize % ENTRIES
}

/// Size of a page whose entry is in a table of `level`.
const fn page_size(level: u32) -> u64 {
    PAGE_SIZE << (9 * (level - 1))
}

const fn is_page(entry: u64, level: u32) -> bool {
    level == 1 || (level < TOP_LEVEL && entry & LARGE != 0)
}

const fn restrict(access: Access, entry: u64) -> Access {
    Access {
        writable: access.writable && entry & WRITABLE != 0,
        executable: access.executable && entry & NO_EXECUTE == 0,
        user: access.user && entry & USER != 0,
    }
}

const fn pat_bit(level: u32) -> u64 {
    if level == 1 { PAT } else { PAT_LARGE }
}

fn encode(mapping: Mapping, level: u32) -> u64 {
    let Mapping {
        physical,
        access,
        cache,
    } = mapping;
    let mut entry = physical | PRESENT;
    for (condition, bits) in [
        (level > 1, LARGE),
        (access.writable, WRITABLE),
        (access.user, USER),
        (!access.executable, NO_EXECUTE),
        (
            cache == Cache::WriteCombining,
            WRITE_THROUGH | pat_bit(level),
        ),
        (cache == Cache::Uncached, WRITE_THROUGH | NO_CACHE),
    ] {
        if condition {
            entry |= bits;
        }
    }
    entry
}

/// Describes the page behind an entry, given the access that all levels allow.
fn decode(entry: u64, level: u32, access: Access) -> Mapping {
    let combining = WRITE_THROUGH | pat_bit(level);
    Mapping {
        physical: entry & ADDRESS & !(page_size(level) - 1),
        access,
        cache: if entry & combining == combining {
            Cache::WriteCombining
        } else if entry & NO_CACHE != 0 {
            Cache::Uncached
        } else {
            Cache::WriteBack
        },
    }
}

fn visit_table(
    memory: &impl TableMemory,
    table: u64,
    level: u32,
    base: u64,
    access: Access,
    visit: &mut impl FnMut(Page),
) {
    for index in 0..ENTRIES {
        let entry = memory.read(table, index);
        if entry & PRESENT == 0 {
            continue;
        }
        let mut address = base + index as u64 * page_size(level);
        if level == TOP_LEVEL && index >= ENTRIES / 2 {
            address |= KERNEL_START;
        }
        let access = restrict(access, entry);
        if is_page(entry, level) {
            visit(Page {
                address,
                size: page_size(level),
                mapping: decode(entry, level, access),
            });
        } else {
            visit_table(memory, entry & ADDRESS, level - 1, address, access, visit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARGE_KERNEL: u64 = 0xffff_9000_0000_0000;
    const PROGRAM: u64 = 0x40_0000;

    /// Physical memory that only has page tables, starting at 1 MiB.
    #[derive(Default)]
    struct Memory {
        tables: Vec<[u64; ENTRIES]>,
        limit: Option<usize>,
    }

    const TABLES_BASE: u64 = 0x10_0000;

    impl TableMemory for Memory {
        fn allocate(&mut self) -> Option<u64> {
            if self.limit.is_some_and(|limit| self.tables.len() >= limit) {
                return None;
            }
            self.tables.push([0; ENTRIES]);
            Some(TABLES_BASE + (self.tables.len() as u64 - 1) * PAGE_SIZE)
        }

        fn read(&self, table: u64, index: usize) -> u64 {
            self.tables[((table - TABLES_BASE) / PAGE_SIZE) as usize][index]
        }

        fn write(&mut self, table: u64, index: usize, entry: u64) {
            self.tables[((table - TABLES_BASE) / PAGE_SIZE) as usize][index] = entry;
        }
    }

    fn setup() -> (Memory, PageTables) {
        let mut memory = Memory::default();
        let tables = PageTables::new(&mut memory).unwrap();
        (memory, tables)
    }

    fn map(
        memory: &mut Memory,
        tables: &PageTables,
        address: u64,
        physical: u64,
        length: u64,
        access: Access,
    ) -> Result<(), MapError> {
        tables.map(memory, address, physical, length, access, Cache::WriteBack)
    }

    fn pages(memory: &Memory, tables: &PageTables) -> Vec<Page> {
        let mut pages = Vec::new();
        tables.for_each_page(memory, &mut |page| pages.push(page));
        pages
    }

    #[test]
    fn empty_tables_lead_nowhere() {
        let (memory, tables) = setup();
        for address in [0, PROGRAM, USER_END, KERNEL_START, u64::MAX] {
            assert_eq!(tables.translate(&memory, address), None);
        }
        assert_eq!(pages(&memory, &tables), []);
    }

    #[test]
    fn pages_lead_to_their_physical_memory() {
        let (mut memory, tables) = setup();
        let access = Access::WRITE.for_programs();
        map(&mut memory, &tables, PROGRAM, 0x7000, 0x3000, access).unwrap();
        for offset in [0, 1, 0xfff, 0x1000, 0x2fff] {
            let found = tables.translate(&memory, PROGRAM + offset).unwrap();
            assert_eq!(found.physical, 0x7000 + offset);
            assert_eq!(found.access, access);
        }
        assert_eq!(tables.translate(&memory, PROGRAM - 1), None);
        assert_eq!(tables.translate(&memory, PROGRAM + 0x3000), None);
    }

    #[test]
    fn large_pages_are_used_only_where_they_fit() {
        let (mut memory, tables) = setup();
        let start = LARGE_KERNEL + LARGE_PAGE_SIZE - 0x2000;
        let physical = LARGE_PAGE_SIZE - 0x2000;
        let length = LARGE_PAGE_SIZE + 0x3000;
        map(&mut memory, &tables, start, physical, length, Access::WRITE).unwrap();
        let sizes: Vec<u64> = pages(&memory, &tables)
            .iter()
            .map(|page| page.size)
            .collect();
        assert_eq!(sizes, [0x1000, 0x1000, LARGE_PAGE_SIZE, 0x1000]);
        for offset in [0, 0x1fff, 0x2000, 0x12_3456, length - 1] {
            let found = tables.translate(&memory, start + offset).unwrap();
            assert_eq!(found.physical, physical + offset);
        }
    }

    #[test]
    fn differently_aligned_memory_gets_small_pages() {
        let (mut memory, tables) = setup();
        let length = 2 * LARGE_PAGE_SIZE;
        map(
            &mut memory,
            &tables,
            LARGE_KERNEL,
            0x5000,
            length,
            Access::READ,
        )
        .unwrap();
        assert_eq!(pages(&memory, &tables).len(), 1024);
    }

    #[test]
    fn device_registers_are_not_cached() {
        let (mut memory, tables) = setup();
        tables
            .map(
                &mut memory,
                LARGE_KERNEL,
                0xfe00_0000,
                PAGE_SIZE,
                Access::WRITE,
                Cache::Uncached,
            )
            .unwrap();
        let page = pages(&memory, &tables)[0];
        assert_eq!(page.mapping.cache, Cache::Uncached);
        let level1 = tables.table(&mut memory, LARGE_KERNEL, 1).unwrap();
        let bits = 1 << 7 | 1 << 4 | 1 << 3;
        let entry = (0..512)
            .map(|index| memory.read(level1, index))
            .find(|e| *e != 0);
        assert_eq!(entry.unwrap() & bits, 1 << 4 | 1 << 3);
    }

    #[test]
    fn cache_type_survives_in_both_page_sizes() {
        let (mut memory, tables) = setup();
        tables
            .map(
                &mut memory,
                LARGE_KERNEL,
                0x8000_0000,
                LARGE_PAGE_SIZE + PAGE_SIZE,
                Access::WRITE,
                Cache::WriteCombining,
            )
            .unwrap();
        let found = pages(&memory, &tables);
        assert_eq!(found.len(), 2);
        for page in found {
            assert_eq!(page.mapping.cache, Cache::WriteCombining);
            let offset = page.address - LARGE_KERNEL;
            assert_eq!(page.mapping.physical, 0x8000_0000 + offset);
        }
        // Entry 5 of the page attribute table is PAT + PWT, without PCD.
        let level2 = tables.table(&mut memory, LARGE_KERNEL, 2).unwrap();
        let entry = memory.read(level2, 0);
        assert_eq!(entry & (1 << 12 | 1 << 4 | 1 << 3), 1 << 12 | 1 << 3);
    }

    #[test]
    fn nothing_is_writable_and_executable() {
        let (mut memory, tables) = setup();
        let both = Access {
            writable: true,
            ..Access::EXECUTE
        };
        for (address, access) in [(LARGE_KERNEL, both), (PROGRAM, both.for_programs())] {
            assert_eq!(
                map(&mut memory, &tables, address, 0, PAGE_SIZE, access),
                Err(MapError::WritableAndExecutable)
            );
        }
        assert_eq!(pages(&memory, &tables), []);
    }

    #[test]
    fn each_half_has_one_owner() {
        let (mut memory, tables) = setup();
        let kernel = Access::READ;
        let program = Access::READ.for_programs();
        for (address, length, access) in [
            (PROGRAM, PAGE_SIZE, kernel),
            (LARGE_KERNEL, PAGE_SIZE, program),
            (USER_END - PAGE_SIZE, 2 * PAGE_SIZE, program),
            (KERNEL_START - PAGE_SIZE, 2 * PAGE_SIZE, kernel),
            (u64::MAX - 0xfff, 2 * PAGE_SIZE, kernel),
        ] {
            assert_eq!(
                map(&mut memory, &tables, address, 0, length, access),
                Err(MapError::WrongHalf),
                "{address:#x}"
            );
        }
        map(
            &mut memory,
            &tables,
            USER_END - PAGE_SIZE,
            0,
            PAGE_SIZE,
            program,
        )
        .unwrap();
        map(&mut memory, &tables, KERNEL_START, 0, PAGE_SIZE, kernel).unwrap();
    }

    #[test]
    fn partial_pages_are_rejected() {
        let (mut memory, tables) = setup();
        for (address, physical, length) in [(1, 0, 4096), (0, 1, 4096), (0, 0, 100)] {
            assert_eq!(
                map(
                    &mut memory,
                    &tables,
                    LARGE_KERNEL + address,
                    physical,
                    length,
                    Access::READ
                ),
                Err(MapError::Unaligned)
            );
        }
    }

    #[test]
    fn only_identical_mappings_can_be_repeated() {
        let (mut memory, tables) = setup();
        let length = LARGE_PAGE_SIZE + PAGE_SIZE;
        map(&mut memory, &tables, LARGE_KERNEL, 0, length, Access::WRITE).unwrap();
        let before = pages(&memory, &tables);
        for (address, physical, length) in [
            (0, 0, length),
            (0x5000, 0x5000, 0x1000),
            (LARGE_PAGE_SIZE, LARGE_PAGE_SIZE, 0x1000),
        ] {
            let address = LARGE_KERNEL + address;
            let again = map(
                &mut memory,
                &tables,
                address,
                physical,
                length,
                Access::WRITE,
            );
            assert_eq!(again, Ok(()));
            for (physical, access) in [
                (physical + LARGE_PAGE_SIZE, Access::WRITE),
                (physical, Access::READ),
            ] {
                let other = map(&mut memory, &tables, address, physical, length, access);
                assert_eq!(other, Err(MapError::AlreadyMapped));
            }
        }
        assert_eq!(pages(&memory, &tables), before);
    }

    #[test]
    fn unmapped_pages_are_gone_and_can_be_mapped_again() {
        let (mut memory, tables) = setup();
        let access = Access::WRITE;
        map(&mut memory, &tables, LARGE_KERNEL, 0x3000, 0x2000, access).unwrap();
        let address = LARGE_KERNEL + PAGE_SIZE;
        assert_eq!(tables.unmap(&mut memory, address), Some(0x4000));
        assert_eq!(tables.translate(&memory, address), None);
        assert_eq!(tables.unmap(&mut memory, address), None);
        assert!(tables.translate(&memory, LARGE_KERNEL).is_some());
        map(&mut memory, &tables, address, 0x9000, PAGE_SIZE, access).unwrap();
        // Large pages are never split.
        let large = LARGE_KERNEL + LARGE_PAGE_SIZE;
        map(&mut memory, &tables, large, 0, LARGE_PAGE_SIZE, access).unwrap();
        assert_eq!(tables.unmap(&mut memory, large), None);
    }

    #[test]
    fn new_address_spaces_share_only_the_kernel() {
        let (mut memory, kernel) = setup();
        let stacks = 0xffff_ff00_0000_0000;
        map(
            &mut memory,
            &kernel,
            LARGE_KERNEL,
            0,
            PAGE_SIZE,
            Access::EXECUTE,
        )
        .unwrap();
        kernel.reserve(&mut memory, stacks, 0x4000).unwrap();
        let first = kernel.new_with_same_kernel(&mut memory).unwrap();
        let second = kernel.new_with_same_kernel(&mut memory).unwrap();
        let access = Access::WRITE.for_programs();
        map(&mut memory, &first, PROGRAM, 0x8000, PAGE_SIZE, access).unwrap();
        assert!(first.translate(&memory, PROGRAM).is_some());
        assert_eq!(second.translate(&memory, PROGRAM), None);
        assert_eq!(kernel.translate(&memory, PROGRAM), None);
        // Reserved ranges show up everywhere without new tables.
        let tables = memory.tables.len();
        map(&mut memory, &kernel, stacks, 0x9000, 0x4000, Access::WRITE).unwrap();
        assert_eq!(memory.tables.len(), tables);
        for space in [first, second] {
            for address in [LARGE_KERNEL, stacks + 0x3000] {
                let mapping = space.translate(&memory, address);
                assert_eq!(mapping, kernel.translate(&memory, address));
                assert!(!mapping.unwrap().access.user);
            }
        }
    }

    #[test]
    fn running_out_of_memory_is_an_error() {
        for limit in 1..4 {
            let mut memory = Memory {
                limit: Some(limit),
                ..Memory::default()
            };
            let tables = PageTables::new(&mut memory).unwrap();
            let result = map(
                &mut memory,
                &tables,
                LARGE_KERNEL,
                0,
                PAGE_SIZE,
                Access::READ,
            );
            assert_eq!(result, Err(MapError::OutOfMemory));
            assert_eq!(tables.translate(&memory, LARGE_KERNEL), None);
        }
    }

    /// The checks behind every pointer that a program gives to the kernel.
    #[test]
    fn programs_only_reach_their_own_memory() {
        let (mut memory, tables) = setup();
        let mut map = |address, physical, length, access| {
            map(&mut memory, &tables, address, physical, length, access).unwrap();
        };
        let read = Access::READ.for_programs();
        map(PROGRAM, 0x1000, 0x2000, read);
        map(
            PROGRAM + 0x2000,
            0x9000,
            0x1000,
            Access::WRITE.for_programs(),
        );
        map(USER_END - PAGE_SIZE, 0xa000, PAGE_SIZE, read);
        map(KERNEL_START, 0, LARGE_PAGE_SIZE, Access::WRITE);
        let may =
            |address, length, write| tables.program_may_access(&memory, address, length, write);
        assert!(may(PROGRAM, 0x3000, false));
        assert!(may(PROGRAM + 0x2fff, 1, true));
        assert!(may(PROGRAM + 0x1ff0, 0x20, false));
        assert!(may(USER_END - 1, 1, false));
        assert!(may(u64::MAX, 0, true));

        assert!(!may(PROGRAM, 1, true), "read-only");
        assert!(!may(PROGRAM + 0x1ff0, 0x20, true), "half read-only");
        assert!(!may(PROGRAM + 0x2fff, 2, false), "past the end");
        assert!(!may(PROGRAM - 1, 2, false), "before the start");
        assert!(!may(0, 1, false), "null");
        assert!(!may(KERNEL_START, 1, false), "kernel");
        assert!(!may(KERNEL_START, 1, true), "kernel");
        assert!(!may(USER_END - 1, 2, false), "leaves the lower half");
        assert!(!may(USER_END, 1, false), "non-canonical");
        assert!(!may(PROGRAM, u64::MAX, false), "overflows");
        assert!(!may(u64::MAX, 2, false), "overflows");
        assert!(!may(PROGRAM, u64::MAX - PROGRAM, false), "everything");
    }

    #[test]
    fn a_denial_at_any_level_counts() {
        for (bits, field) in [(WRITABLE, "write"), (USER, "user"), (NO_EXECUTE, "run")] {
            for level in 1..=TOP_LEVEL {
                let (mut memory, tables) = setup();
                let access = if field == "run" {
                    Access::EXECUTE
                } else {
                    Access::WRITE
                };
                let access = access.for_programs();
                map(&mut memory, &tables, PROGRAM, 0, PAGE_SIZE, access).unwrap();
                let table = tables.table(&mut memory, PROGRAM, level).unwrap();
                let entry = memory.read(table, index(PROGRAM, level));
                memory.write(table, index(PROGRAM, level), entry ^ bits);
                let found = tables.translate(&memory, PROGRAM).unwrap().access;
                let granted = match field {
                    "write" => found.writable,
                    "user" => found.user,
                    _ => found.executable,
                };
                assert!(!granted, "{field} at level {level}");
            }
        }
    }

    #[test]
    fn ranges_are_split_at_page_boundaries() {
        let split = |address, length| split_at_pages(address, length).collect::<Vec<_>>();
        assert_eq!(split(0x1000, 0), []);
        assert_eq!(split(0x1ffe, 2), [(0x1ffe, 2)]);
        assert_eq!(
            split(0x1ffe, 0x1005),
            [(0x1ffe, 2), (0x2000, 0x1000), (0x3000, 3)]
        );
    }
}
