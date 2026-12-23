//! Interrupt descriptor table, exception handling and IRQ dispatch.
//!
//! Stable Rust has no `x86-interrupt` calling convention, so small assembly
//! stubs save the registers and call [`trap_dispatch`] with a [`TrapFrame`].

use core::arch::global_asm;
use core::sync::atomic::{AtomicU64, Ordering};

use spin::Once;
use x86_64::registers::control::Cr2;
use x86_64::structures::idt::InterruptDescriptorTable;
use x86_64::{PrivilegeLevel, VirtAddr};

use super::{gdt, pic, timer, user};
use crate::drivers::keyboard;

/// Vectors 0..32 are CPU exceptions, 32..48 the sixteen PIC lines.
const VECTOR_COUNT: usize = 48;

const VECTOR_NMI: u64 = 2;
pub const VECTOR_BREAKPOINT: u64 = 3;
const VECTOR_DOUBLE_FAULT: u64 = 8;
pub const VECTOR_PAGE_FAULT: u64 = 14;
const VECTOR_MACHINE_CHECK: u64 = 18;

/// CPU state at the time of the trap, in the order the stubs push it.
#[repr(C)]
#[derive(Clone, Debug, Default)]
pub struct TrapFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error_code: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

impl TrapFrame {
    /// Whether the CPU was in user mode.
    pub fn is_from_program(&self) -> bool {
        self.cs & 0b11 == PrivilegeLevel::Ring3 as u64
    }
}

// Every stub leaves the same layout behind: the CPU pushes an error code for
// some exceptions only, so the others push a zero in its place. The CPU aligns
// the stack to 16 bytes before pushing its frame, and 22 quadwords keep it
// aligned for the call.
//
// A program can set flags that must not affect the kernel: the direction of
// string instructions, and AC, which switches SMAP off. The gates leave
// both alone, so the common path resets all flags. Interrupts stay disabled.
global_asm!(
    r#"
    .altmacro
    .macro trap_stub vector
        .align 16
        trap_stub_\vector:
        .if (\vector == 8) || (\vector >= 10 && \vector <= 14) || (\vector == 17) || (\vector == 21) || (\vector == 29) || (\vector == 30)
        .else
            push 0
        .endif
        push \vector
        jmp trap_common
    .endm
    .macro trap_entry vector
        .quad trap_stub_\vector
    .endm

    .section .text.trap_stubs, "ax", @progbits
    .set i, 0
    .rept {count}
        trap_stub %i
        .set i, i + 1
    .endr
    trap_stub {system_call}

    .align 16
    trap_common:
        push rax
        push rbx
        push rcx
        push rdx
        push rsi
        push rdi
        push rbp
        push r8
        push r9
        push r10
        push r11
        push r12
        push r13
        push r14
        push r15
        push 2
        popfq
        mov rdi, rsp
        call {dispatch}
        pop r15
        pop r14
        pop r13
        pop r12
        pop r11
        pop r10
        pop r9
        pop r8
        pop rbp
        pop rdi
        pop rsi
        pop rdx
        pop rcx
        pop rbx
        pop rax
        add rsp, 16
        iretq

    .section .rodata.trap_stubs, "a", @progbits
    .align 8
    .global TRAP_STUBS
    TRAP_STUBS:
    .set i, 0
    .rept {count}
        trap_entry %i
        .set i, i + 1
    .endr
    trap_entry {system_call}
    .noaltmacro
    .text
    "#,
    count = const VECTOR_COUNT,
    system_call = const clos_abi::VECTOR,
    dispatch = sym trap_dispatch,
);

unsafe extern "C" {
    static TRAP_STUBS: [u64; VECTOR_COUNT + 1];
}

static IDT: Once<InterruptDescriptorTable> = Once::new();
static BREAKPOINTS: AtomicU64 = AtomicU64::new(0);

/// Builds and loads the IDT.
///
/// # Safety
///
/// Must run once with interrupts disabled, after [`gdt::init`].
pub unsafe fn init() {
    let idt = IDT.call_once(|| {
        let mut idt = InterruptDescriptorTable::new();
        // SAFETY: the table is defined in this file with one entry per vector
        // below `VECTOR_COUNT`, and the one for system calls at the end.
        let stub = |vector: usize| VirtAddr::new(unsafe { TRAP_STUBS[vector] });
        macro_rules! exceptions {
            ($($vector:literal => $field:ident $(on $stack:expr)?;)*) => {
                $({
                    // SAFETY: each stub matches its vector's stack layout.
                    let options = unsafe { idt.$field.set_handler_addr(stub($vector)) };
                    // SAFETY: the index names a dedicated stack from the TSS.
                    $(unsafe { options.set_stack_index($stack) };)?
                    let _ = options;
                })*
            };
        }
        exceptions! {
            0 => divide_error;
            1 => debug;
            2 => non_maskable_interrupt on gdt::NMI_STACK;
            3 => breakpoint;
            4 => overflow;
            5 => bound_range_exceeded;
            6 => invalid_opcode;
            7 => device_not_available;
            8 => double_fault on gdt::DOUBLE_FAULT_STACK;
            10 => invalid_tss;
            11 => segment_not_present;
            12 => stack_segment_fault;
            13 => general_protection_fault;
            14 => page_fault on gdt::PAGE_FAULT_STACK;
            16 => x87_floating_point;
            17 => alignment_check;
            18 => machine_check on gdt::MACHINE_CHECK_STACK;
            19 => simd_floating_point;
            20 => virtualization;
            21 => cp_protection_exception;
            28 => hv_injection_exception;
            29 => vmm_communication_exception;
            30 => security_exception;
        }
        for vector in pic::FIRST_VECTOR as usize..VECTOR_COUNT {
            // SAFETY: IRQ stubs push a zero error code, as the common path expects.
            unsafe { idt[vector as u8].set_handler_addr(stub(vector)) };
        }
        // SAFETY: this stub pushes a zero error code as well. It is the only gate
        // that programs may use. Like the others, it disables interrupts.
        unsafe { idt[clos_abi::VECTOR].set_handler_addr(stub(VECTOR_COUNT)) }
            .set_privilege_level(PrivilegeLevel::Ring3);
        idt
    });
    idt.load();
}

/// Common entry point for every exception and interrupt.
extern "C" fn trap_dispatch(frame: &TrapFrame) {
    if frame.is_from_program() && !is_hardware_failure(frame.vector) {
        let fault_address = Cr2::read_raw();
        if let Some(line) = irq_line(frame.vector) {
            irq(line);
        }
        // SAFETY: the frame came from a program, so `user::run` is waiting for
        // it, and this handler holds no locks and has nothing left to do.
        unsafe { user::leave(frame, fault_address) }
    }
    match frame.vector {
        VECTOR_BREAKPOINT => {
            BREAKPOINTS.fetch_add(1, Ordering::Relaxed);
        }
        VECTOR_PAGE_FAULT | VECTOR_DOUBLE_FAULT => {
            crate::panic::fatal_exception(frame, Some(Cr2::read_raw()))
        }
        vector => match irq_line(vector) {
            Some(line) => irq(line),
            None => crate::panic::fatal_exception(frame, None),
        },
    }
}

/// Problems of the machine or the kernel, whoever was running at that moment.
fn is_hardware_failure(vector: u64) -> bool {
    matches!(
        vector,
        VECTOR_NMI | VECTOR_DOUBLE_FAULT | VECTOR_MACHINE_CHECK
    )
}

/// Which PIC line a vector belongs to, if it is not an exception or a call.
pub fn irq_line(vector: u64) -> Option<u8> {
    let first = u64::from(pic::FIRST_VECTOR);
    (first..VECTOR_COUNT as u64)
        .contains(&vector)
        .then(|| (vector - first) as u8)
}

fn irq(line: u8) {
    if pic::is_spurious(line) {
        return;
    }
    match line {
        pic::IRQ_TIMER => timer::on_tick(),
        pic::IRQ_KEYBOARD => keyboard::on_interrupt(),
        // Every other line is masked, so nothing is expected here.
        _ => {}
    }
    pic::end_of_interrupt(line);
}

/// Number of breakpoint exceptions handled so far.
pub fn breakpoint_count() -> u64 {
    BREAKPOINTS.load(Ordering::Relaxed)
}

/// Human-readable name of an exception vector.
pub const fn exception_name(vector: u64) -> &'static str {
    match vector {
        0 => "divide error",
        1 => "debug",
        2 => "non-maskable interrupt",
        3 => "breakpoint",
        4 => "overflow",
        5 => "bound range exceeded",
        6 => "invalid opcode",
        7 => "device not available",
        8 => "double fault",
        10 => "invalid TSS",
        11 => "segment not present",
        12 => "stack segment fault",
        13 => "general protection fault",
        14 => "page fault",
        16 => "x87 floating point",
        17 => "alignment check",
        18 => "machine check",
        19 => "SIMD floating point",
        20 => "virtualization",
        21 => "control protection",
        28 => "hypervisor injection",
        29 => "VMM communication",
        30 => "security exception",
        _ => "unknown exception",
    }
}
