//! Global descriptor table and task state segment.
//!
//! Limine's GDT lives in memory that belongs to the bootloader, so CLOS loads
//! its own. The TSS provides separate stacks for the faults that can happen
//! when the normal kernel stack is no longer usable.

use core::cell::UnsafeCell;
use core::ptr::addr_of;

use spin::Once;
use x86_64::VirtAddr;
use x86_64::instructions::segmentation::{CS, DS, ES, FS, GS, SS, Segment};
use x86_64::instructions::tables::load_tss;
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable, SegmentSelector};
use x86_64::structures::tss::TaskStateSegment;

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
    code: SegmentSelector,
    data: SegmentSelector,
    tss: SegmentSelector,
}

static TSS: Once<TaskStateSegment> = Once::new();
static TABLES: Once<Tables> = Once::new();

/// Loads the kernel's GDT and TSS.
///
/// # Safety
///
/// Must run once on the boot CPU with interrupts disabled.
pub unsafe fn init() {
    let tss = TSS.call_once(|| {
        let mut tss = TaskStateSegment::new();
        for (index, stack) in FAULT_STACKS.iter().enumerate() {
            let top = VirtAddr::from_ptr(addr_of!(*stack)) + STACK_SIZE as u64;
            tss.interrupt_stack_table[index] = top;
        }
        tss
    });
    let tables = TABLES.call_once(|| {
        let mut gdt = GlobalDescriptorTable::new();
        let code = gdt.append(Descriptor::kernel_code_segment());
        let data = gdt.append(Descriptor::kernel_data_segment());
        let tss = gdt.append(Descriptor::tss_segment(tss));
        Tables {
            gdt,
            code,
            data,
            tss,
        }
    });
    tables.gdt.load();
    // SAFETY: the selectors come from the table that was just loaded, which is
    // 'static, and describe flat 64-bit kernel segments.
    unsafe {
        CS::set_reg(tables.code);
        SS::set_reg(tables.data);
        DS::set_reg(tables.data);
        ES::set_reg(tables.data);
        FS::set_reg(SegmentSelector::NULL);
        GS::set_reg(SegmentSelector::NULL);
        load_tss(tables.tss);
    }
}
