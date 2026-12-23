//! Global descriptor table and task state segment.
//!
//! Limine's GDT lives in memory that belongs to the bootloader, so CLOS loads
//! its own. The TSS names the stacks that the CPU switches to: one for whatever
//! interrupts a program, and one for each fault that can happen when the normal
//! kernel stack is no longer usable. It has no I/O permission bitmap, so programs
//! cannot use any port.

use core::cell::UnsafeCell;
use core::ptr::addr_of;

use spin::Once;
use x86_64::PrivilegeLevel;
use x86_64::VirtAddr;
use x86_64::instructions::segmentation::{CS, DS, ES, FS, GS, SS, Segment};
use x86_64::instructions::tables::load_tss;
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable, SegmentSelector};
use x86_64::structures::tss::TaskStateSegment;

pub const KERNEL_CODE: SegmentSelector = SegmentSelector::new(1, PrivilegeLevel::Ring0);
pub const KERNEL_DATA: SegmentSelector = SegmentSelector::new(2, PrivilegeLevel::Ring0);
pub const USER_DATA: SegmentSelector = SegmentSelector::new(3, PrivilegeLevel::Ring3);
pub const USER_CODE: SegmentSelector = SegmentSelector::new(4, PrivilegeLevel::Ring3);

pub const DOUBLE_FAULT_STACK: u16 = 0;
pub const PAGE_FAULT_STACK: u16 = 1;
pub const NMI_STACK: u16 = 2;
pub const MACHINE_CHECK_STACK: u16 = 3;

const STACK_COUNT: usize = 4;
const STACK_SIZE: usize = 32 * 1024;

#[repr(C, align(16))]
struct FaultStack(UnsafeCell<[u8; STACK_SIZE]>);

// SAFETY: only the CPU uses the memory, when it switches stacks on a fault.
unsafe impl Sync for FaultStack {}

static FAULT_STACKS: [FaultStack; STACK_COUNT] =
    [const { FaultStack(UnsafeCell::new([0; STACK_SIZE])) }; STACK_COUNT];

struct Tables {
    gdt: GlobalDescriptorTable,
    tss: SegmentSelector,
}

/// Read by the CPU whenever it switches stacks.
struct Tss(UnsafeCell<TaskStateSegment>);

// SAFETY: written only by `init` and `set_program_stack`, whose contracts rule
// out that anything else uses it at the same time.
unsafe impl Sync for Tss {}

static TSS: Tss = Tss(UnsafeCell::new(TaskStateSegment::new()));
static TABLES: Once<Tables> = Once::new();

/// Loads the kernel's GDT and TSS.
///
/// # Safety
///
/// Must run once on the boot CPU with interrupts disabled.
pub unsafe fn init() {
    let mut tss = TaskStateSegment::new();
    for (index, stack) in FAULT_STACKS.iter().enumerate() {
        let top = VirtAddr::from_ptr(addr_of!(*stack)) + STACK_SIZE as u64;
        tss.interrupt_stack_table[index] = top;
    }
    // SAFETY: the CPU does not know this segment yet, and nothing else runs.
    unsafe { TSS.0.get().write(tss) };
    let tables = TABLES.call_once(|| {
        let mut gdt = GlobalDescriptorTable::new();
        for (descriptor, expected) in [
            (Descriptor::kernel_code_segment(), KERNEL_CODE),
            (Descriptor::kernel_data_segment(), KERNEL_DATA),
            (Descriptor::user_data_segment(), USER_DATA),
            (Descriptor::user_code_segment(), USER_CODE),
        ] {
            assert_eq!(gdt.append(descriptor), expected);
        }
        // SAFETY: the segment is a static, so it is valid forever.
        let tss = gdt.append(unsafe { Descriptor::tss_segment_unchecked(TSS.0.get()) });
        Tables { gdt, tss }
    });
    tables.gdt.load();
    // SAFETY: the selectors come from the table that was just loaded, which is
    // 'static, and describe flat 64-bit kernel segments.
    unsafe {
        CS::set_reg(KERNEL_CODE);
        SS::set_reg(KERNEL_DATA);
        DS::set_reg(KERNEL_DATA);
        ES::set_reg(KERNEL_DATA);
        FS::set_reg(SegmentSelector::NULL);
        GS::set_reg(SegmentSelector::NULL);
        load_tss(tables.tss);
    }
}

/// Sets the stack that the CPU switches to when something interrupts a program.
///
/// # Safety
///
/// `top` must be the end of a mapped stack that nothing else uses, and
/// interrupts must be disabled.
pub unsafe fn set_program_stack(top: VirtAddr) {
    // SAFETY: with interrupts disabled and a single CPU, nothing reads or writes
    // the segment now. The field is not aligned, because the CPU defines it so.
    unsafe {
        (&raw mut (*TSS.0.get()).privilege_stack_table[0]).write_unaligned(top);
    }
}
