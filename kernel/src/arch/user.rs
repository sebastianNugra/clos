//! Running programs in ring 3.
//!
//! [`run`] is a plain function call for the rest of the kernel: it lets a program
//! run until something needs the kernel, and returns what it was. Whatever stops
//! the program enters through [`super::traps`], which calls [`leave`] to go back
//! to where [`run`] was called.

use core::arch::naked_asm;
use core::cell::UnsafeCell;
use core::mem::offset_of;

use clos_core::paging::{PageTables, USER_END};
use clos_core::program::Fault;
use clos_core::syscall::Request;
use x86_64::VirtAddr;

use super::gdt;
use super::traps::{self, TrapFrame, VECTOR_PAGE_FAULT};
use crate::memory::paging;
use crate::memory::stack::KernelStack;

/// Interrupts are always enabled in programs.
const INTERRUPTS_ENABLED: u64 = 1 << 9;
/// The flags that belong to a program: the results of calculations, single
/// steps, direction, alignment checks and the CPUID test. Not among them are the
/// ones that give access to ports or change how interrupts return.
const PROGRAM_FLAGS: u64 = 0x24_0dd5;

/// Registers of a program that is not running at the moment.
pub struct Context(TrapFrame);

impl Context {
    /// State of a program that starts at `entry` with two arguments. All other
    /// registers are zero, so nothing of the kernel can be found there.
    pub fn new(entry: u64, stack: u64, arguments: [u64; 2]) -> Self {
        Self(TrapFrame {
            rip: entry,
            rsp: stack,
            rdi: arguments[0],
            rsi: arguments[1],
            ..TrapFrame::default()
        })
    }

    /// Answers a system call.
    pub fn set_result(&mut self, value: u64) {
        self.0.rax = value;
    }
}

/// Why a program does not run any more.
pub enum Stop {
    /// Something that has nothing to do with it. It can go on.
    Interrupt,
    Call(Request),
    Fault(Fault),
}

/// What [`leave`] hands over to [`run`].
struct Handover {
    /// Stack pointer of the kernel while a program runs.
    kernel_stack: u64,
    frame: Option<TrapFrame>,
    fault_address: u64,
}

struct Shared(UnsafeCell<Handover>);

// SAFETY: there is one CPU, and both users run with interrupts disabled.
unsafe impl Sync for Shared {}

static HANDOVER: Shared = Shared(UnsafeCell::new(Handover {
    kernel_stack: 0,
    frame: None,
    fault_address: 0,
}));

/// Lets a program run until it stops for any reason.
///
/// # Safety
///
/// The upper half of `space` must be the kernel's, and its lower half must only
/// lead to memory that belongs to the program.
pub unsafe fn run(context: &mut Context, space: PageTables, stack: &KernelStack) -> Stop {
    super::without_interrupts(|| {
        let frame = &mut context.0;
        // Whatever the program did to its registers, it only gets ring 3.
        frame.cs = u64::from(gdt::USER_CODE.0);
        frame.ss = u64::from(gdt::USER_DATA.0);
        frame.rflags = frame.rflags & PROGRAM_FLAGS | INTERRUPTS_ENABLED;
        // Returning to an invalid address would be a fault of the kernel. No
        // program has executable memory that leads there, but do not count on it.
        assert!(frame.rip < USER_END, "a program left its address space");

        let handover = HANDOVER.0.get();
        // SAFETY: the kernel is mapped in both address spaces, so switching does
        // not affect it. The stack is mapped and only used here. `enter` returns
        // once `leave` has filled the handover, which nobody else uses.
        unsafe {
            gdt::set_program_stack(VirtAddr::new(stack.top()));
            paging::activate(space);
            enter(frame, &raw mut (*handover).kernel_stack);
            paging::activate(paging::kernel());
            *frame = (*handover).frame.take().expect("a program stopped");
            stop_of(frame, (*handover).fault_address)
        }
    })
}

fn stop_of(frame: &TrapFrame, fault_address: u64) -> Stop {
    if frame.vector == u64::from(clos_abi::VECTOR) {
        Stop::Call(Request {
            number: frame.rax,
            arguments: [frame.rdi, frame.rsi, frame.rdx],
        })
    } else if traps::irq_line(frame.vector).is_some() {
        Stop::Interrupt
    } else {
        Stop::Fault(Fault {
            vector: frame.vector,
            name: traps::exception_name(frame.vector),
            error_code: frame.error_code,
            address: (frame.vector == VECTOR_PAGE_FAULT).then_some(fault_address),
            instruction: frame.rip,
        })
    }
}

/// Goes back to [`run`], leaving the program and the current stack behind.
///
/// # Safety
///
/// Only for trap handlers, with the frame of a trap that came from ring 3. The
/// caller must not hold anything that needs to be released.
pub unsafe fn leave(frame: &TrapFrame, fault_address: u64) -> ! {
    let handover = HANDOVER.0.get();
    // SAFETY: a program was running, so `run` waits inside `enter` and does not
    // use the handover. Its stack pointer is still valid for the same reason.
    unsafe {
        (*handover).frame = Some(frame.clone());
        (*handover).fault_address = fault_address;
        resume((*handover).kernel_stack)
    }
}

/// Saves what the C calling convention asks for, stores the stack pointer and
/// drops to ring 3 with the registers of `frame`.
///
/// `iretq` takes its operands from the kernel's stack. If it failed, the
/// exception would be reported like any other of the kernel.
#[unsafe(naked)]
unsafe extern "C" fn enter(frame: *const TrapFrame, kernel_stack: *mut u64) {
    naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "mov [rsi], rsp",
        "push qword ptr [rdi + {ss}]",
        "push qword ptr [rdi + {rsp}]",
        "push qword ptr [rdi + {rflags}]",
        "push qword ptr [rdi + {cs}]",
        "push qword ptr [rdi + {rip}]",
        "mov r15, [rdi + {r15}]",
        "mov r14, [rdi + {r14}]",
        "mov r13, [rdi + {r13}]",
        "mov r12, [rdi + {r12}]",
        "mov r11, [rdi + {r11}]",
        "mov r10, [rdi + {r10}]",
        "mov r9, [rdi + {r9}]",
        "mov r8, [rdi + {r8}]",
        "mov rbp, [rdi + {rbp}]",
        "mov rsi, [rdi + {rsi}]",
        "mov rdx, [rdi + {rdx}]",
        "mov rcx, [rdi + {rcx}]",
        "mov rbx, [rdi + {rbx}]",
        "mov rax, [rdi + {rax}]",
        "mov rdi, [rdi + {rdi}]",
        "iretq",
        ss = const offset_of!(TrapFrame, ss),
        rsp = const offset_of!(TrapFrame, rsp),
        rflags = const offset_of!(TrapFrame, rflags),
        cs = const offset_of!(TrapFrame, cs),
        rip = const offset_of!(TrapFrame, rip),
        r15 = const offset_of!(TrapFrame, r15),
        r14 = const offset_of!(TrapFrame, r14),
        r13 = const offset_of!(TrapFrame, r13),
        r12 = const offset_of!(TrapFrame, r12),
        r11 = const offset_of!(TrapFrame, r11),
        r10 = const offset_of!(TrapFrame, r10),
        r9 = const offset_of!(TrapFrame, r9),
        r8 = const offset_of!(TrapFrame, r8),
        rbp = const offset_of!(TrapFrame, rbp),
        rsi = const offset_of!(TrapFrame, rsi),
        rdx = const offset_of!(TrapFrame, rdx),
        rcx = const offset_of!(TrapFrame, rcx),
        rbx = const offset_of!(TrapFrame, rbx),
        rax = const offset_of!(TrapFrame, rax),
        rdi = const offset_of!(TrapFrame, rdi),
    )
}

/// Returns from [`enter`]. Also replaces the data segments that the program may
/// have loaded, so that the next one does not find them.
#[unsafe(naked)]
unsafe extern "C" fn resume(kernel_stack: u64) -> ! {
    naked_asm!(
        "mov rsp, rdi",
        "mov eax, {data}",
        "mov ss, eax",
        "mov ds, eax",
        "mov es, eax",
        "xor eax, eax",
        "mov fs, eax",
        "mov gs, eax",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbp",
        "pop rbx",
        "ret",
        data = const gdt::KERNEL_DATA.0,
    )
}
