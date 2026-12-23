//! What every CLOS program needs: a start, system calls, output and an end.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod heap;
pub mod network;
pub mod sys;

use core::fmt;
use core::panic::PanicInfo;

/// Code that a program ends with after a panic.
const PANICKED: u8 = 101;

/// Declares the main function of a program. It gets the text that was typed
/// after the program's name and returns the exit code.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        /// First instruction of the program. The kernel sets up the stack and
        /// leaves the argument in the registers of the first two parameters.
        #[unsafe(naked)]
        #[unsafe(no_mangle)]
        unsafe extern "C" fn _start() -> ! {
            core::arch::naked_asm!(
                "xor ebp, ebp",
                "call {start}",
                "ud2",
                start = sym start,
            )
        }

        unsafe extern "C" fn start(argument: *const u8, length: usize) -> ! {
            // SAFETY: called once, with what the kernel left in the registers.
            let argument = unsafe { $crate::argument(argument, length) };
            $crate::sys::exit($main(argument))
        }
    };
}

/// Turns the registers that a program starts with into its argument.
///
/// # Safety
///
/// They must come from the kernel, which places valid UTF-8 there and never
/// changes it.
pub unsafe fn argument(address: *const u8, length: usize) -> &'static str {
    // SAFETY: forwarded from this function's contract.
    unsafe { core::str::from_utf8_unchecked(core::slice::from_raw_parts(address, length)) }
}

/// Gives a program memory that it can allocate from, in bytes.
#[macro_export]
macro_rules! heap {
    ($size:expr) => {
        #[global_allocator]
        static HEAP: $crate::heap::ProgramHeap<{ $size }> = $crate::heap::ProgramHeap::new();
    };
}

struct Terminal;

impl fmt::Write for Terminal {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        sys::write(text).map_err(|_| fmt::Error)
    }
}

/// Used by the macros. Output that fails is lost, there is nowhere to report it.
pub fn print(args: fmt::Arguments) {
    let _ = fmt::Write::write_fmt(&mut Terminal, args);
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => { $crate::print(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! println {
    ($($arg:tt)*) => { $crate::print(format_args!("{}\n", format_args!($($arg)*))) };
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("panic: {}", info.message());
    sys::exit(PANICKED)
}
