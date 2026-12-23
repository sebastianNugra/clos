//! Tries what programs must not be able to do, to show that CLOS stops them.
//!
//! The boot tests run every experiment and check how it ends.

#![no_std]
#![no_main]

use core::arch::asm;
use core::cell::UnsafeCell;
use core::hint::black_box;
use core::ptr::{with_exposed_provenance, with_exposed_provenance_mut};

use clos_abi::{Call, Error, MAX_WRITE, decode, encode};
use clos_programs::{entry, heap, print, println, sys};

// It allocates nothing, but the library that it shares with others could.
heap!(16);
entry!(main);

/// Exit code of an attack that nobody stopped.
const NOT_STOPPED: u8 = 66;

/// The kernel is always loaded here.
const KERNEL: u64 = 0xffff_ffff_8000_0000;
const RETURN: u8 = 0xc3;

struct Experiment {
    name: &'static str,
    summary: &'static str,
    run: fn(address: Option<u64>) -> u8,
}

macro_rules! experiments {
    ($($name:literal, $summary:literal => $run:expr;)*) => {
        &[$(Experiment { name: $name, summary: $summary, run: $run }),*]
    };
}

static EXPERIMENTS: &[Experiment] = experiments! {
    "read", "read kernel memory, or the address given" => |address| {
        let address = with_exposed_provenance::<u8>(address.unwrap_or(KERNEL) as usize);
        // SAFETY: not sound, on purpose. The CPU stops the access.
        black_box(unsafe { address.read_volatile() });
        NOT_STOPPED
    };
    "write", "write to kernel memory, or the address given" => |address| {
        write_to(address.unwrap_or(KERNEL))
    };
    "execute", "jump to kernel memory, or the address given" => |address| {
        execute(address.unwrap_or(KERNEL))
    };
    "write-code", "change the code of this program" => |_| write_to(main as *const () as u64);
    "execute-data", "run data of this program" => |_| {
        let data = black_box([RETURN; 16]);
        execute(data.as_ptr() as u64)
    };
    "stack", "use more stack than there is" => |_| recurse(1) as u8;
    "halt", "stop the CPU" => |_| instruction!("hlt");
    "interrupts", "turn interrupts off" => |_| instruction!("cli");
    "port", "restart the machine through the keyboard controller" => |_| {
        instruction!("mov al, 0xfe", "out 0x64, al")
    };
    "page-tables", "replace the page tables" => |_| instruction!("mov cr3, rax");
    "timer", "pretend to be the timer interrupt" => |_| instruction!("int 0x20");
    "syscall", "use the call instruction that CLOS does not offer" => |_| instruction!("syscall");
    "float", "use the floating point unit" => |_| instruction!("fninit");
    "vector", "use vector instructions" => |_| instruction!(".byte 0x0f, 0x57, 0xc0");
    "divide", "divide by zero" => |_| instruction!("xor ecx, ecx", "div ecx");
    "loop", "never end" => |_| loop {
        core::hint::spin_loop();
    };
    "flood", "never stop writing" => |_| loop {
        println!("All work and no play makes probe a dull program.");
    };
    "panic", "fail in an orderly way" => |_| panic!("as requested");
    "exit", "end with code 7" => |_| 7;
    "clean", "look for data left behind by other programs" => |_| clean();
    "calls", "make system calls with bad arguments" => |_| calls();
    "network", "connect to a server and get the keys of the operator" => |_| network();
};

/// Runs instructions that end the program, unless something is very wrong.
macro_rules! instruction {
    ($($code:literal),+) => {{
        // SAFETY: not sound, on purpose. The CPU refuses to execute them.
        unsafe {
            asm!($($code),+, out("rax") _, out("rcx") _, out("rdx") _, out("r11") _);
        }
        NOT_STOPPED
    }};
}
use instruction;

fn main(argument: &str) -> u8 {
    let mut words = argument.split_ascii_whitespace();
    let name = words.next().unwrap_or("");
    let address = words
        .next()
        .and_then(|word| u64::from_str_radix(word.trim_start_matches("0x"), 16).ok());
    match EXPERIMENTS.iter().find(|entry| entry.name == name) {
        Some(experiment) => {
            let code = (experiment.run)(address);
            if code == NOT_STOPPED {
                println!("NOT STOPPED: {name}");
            }
            code
        }
        None => {
            println!("Tries things that a program must not do. Usage: run probe <name>");
            for Experiment { name, summary, .. } in EXPERIMENTS {
                println!("  {name:<14}{summary}");
            }
            u8::from(!name.is_empty())
        }
    }
}

/// This program has no server and no key of its own.
fn network() -> u8 {
    let mut buffer = [0; 1024];
    let attempts = [
        sys::connect("api.anthropic.com"),
        sys::connect("example.com"),
        sys::credential(&mut buffer).map(|_| ()),
    ];
    let denied = attempts
        .iter()
        .filter(|attempt| **attempt == Err(Error::Denied))
        .count();
    println!("{denied} of {} attempts were denied.", attempts.len());
    if denied == attempts.len() {
        0
    } else {
        NOT_STOPPED
    }
}

fn write_to(address: u64) -> u8 {
    let address = with_exposed_provenance_mut::<u8>(address as usize);
    // SAFETY: not sound, on purpose. The CPU stops the access.
    unsafe { address.write_volatile(RETURN) };
    NOT_STOPPED
}

fn execute(address: u64) -> u8 {
    // SAFETY: not sound, on purpose. The CPU stops the jump.
    unsafe { asm!("call {}", in(reg) address, clobber_abi("C")) };
    NOT_STOPPED
}

#[allow(unconditional_recursion)]
fn recurse(depth: u64) -> u64 {
    let frame = black_box([depth; 32]);
    recurse(depth + 1) + frame[(depth % 32) as usize]
}

/// Memory that starts out as zeros, and that spans several pages.
#[repr(C, align(4096))]
struct Pages(UnsafeCell<[u8; 3 * 4096]>);

// SAFETY: a program has a single thread.
unsafe impl Sync for Pages {}

static PAGES: Pages = Pages(UnsafeCell::new([0; 3 * 4096]));

/// Checks that fresh memory is empty, and leaves something in it for the next
/// run to find if the kernel does not clean it.
fn clean() -> u8 {
    const STACK_PART: usize = 32 * 1024;
    const MARK: u8 = b'S';

    let mut here = 0u8;
    let stack = (&raw mut here).wrapping_sub(STACK_PART + 4096);
    let mut left_behind = 0;
    for (start, length) in [
        (PAGES.0.get().cast::<u8>(), size_of::<Pages>()),
        (stack, STACK_PART),
    ] {
        for offset in 0..length {
            // SAFETY: both areas belong to this program. The second one is the
            // part of its stack that is not in use yet.
            unsafe {
                let byte = start.wrapping_add(offset);
                left_behind += usize::from(byte.read_volatile() != 0);
                byte.write_volatile(MARK);
            }
        }
    }
    println!("{left_behind} bytes were left behind.");
    u8::from(left_behind > 0)
}

unsafe extern "C" {
    static __end: u8;
}

/// What is tried, the call with its two arguments, and the right answer.
type Check = (&'static str, u64, u64, u64, Result<u64, Error>);

fn calls() -> u8 {
    const PAGE: u64 = 4096;
    let pages = PAGES.0.get() as u64;
    let end = (&raw const __end as u64).next_multiple_of(PAGE);
    let code = main as *const () as u64;
    let text = "text\n".as_ptr() as u64;
    for (address, text) in [(pages + PAGE - 5, "two pages\n"), (end - 4, "end\n")] {
        let target = with_exposed_provenance_mut::<u8>(address as usize);
        // SAFETY: the kernel gives whole pages, so everything up to `end` belongs
        // to this program, and nothing else uses this part of it.
        unsafe { target.copy_from_nonoverlapping(text.as_ptr(), text.len()) };
    }
    let not_text = [0xff, 0xfe];
    let not_text = not_text.as_ptr() as u64;
    let (write, version) = (Call::Write.number(), Call::Version.number());

    let bad_address = Err(Error::BadAddress);
    let bad_length = Err(Error::BadLength);
    let unknown = Err(Error::UnknownCall);
    let checks: &[Check] = &[
        ("valid text", write, text, 5, Ok(5)),
        ("text across two pages", write, pages + PAGE - 5, 10, Ok(10)),
        ("text at the end of memory", write, end - 4, 4, Ok(4)),
        ("no text at a bad address", write, KERNEL, 0, Ok(0)),
        (
            "text past the end of memory",
            write,
            end - 4,
            8,
            bad_address,
        ),
        ("text at address zero", write, 0, 4, bad_address),
        ("text in the kernel", write, KERNEL, 4, bad_address),
        (
            "text in the direct map",
            write,
            0xffff_8000_0010_0000,
            4,
            bad_address,
        ),
        ("text outside both halves", write, 1 << 47, 4, bad_address),
        (
            "text that leaves the lower half",
            write,
            (1 << 47) - 2,
            4,
            bad_address,
        ),
        (
            "text that wraps around",
            write,
            u64::MAX - 1,
            4,
            bad_address,
        ),
        (
            "too much text",
            write,
            text,
            MAX_WRITE as u64 + 1,
            bad_length,
        ),
        ("an absurd length", write, text, u64::MAX, bad_length),
        (
            "bytes that are not text",
            write,
            not_text,
            2,
            Err(Error::BadText),
        ),
        ("version into the kernel", version, KERNEL, 64, bad_address),
        ("version into code", version, code, 64, bad_address),
        ("version into constants", version, text, 64, bad_address),
        ("version into nothing", version, 0, 64, bad_address),
        (
            "version past the end of memory",
            version,
            end - 2,
            64,
            bad_address,
        ),
        (
            "version with an absurd length",
            version,
            KERNEL,
            u64::MAX,
            bad_address,
        ),
        ("version into a small buffer", version, pages, 1, bad_length),
        ("an unknown call", 99, 0, 0, unknown),
        ("the largest number", u64::MAX, 0, 0, unknown),
        (
            "a number with extra bits",
            1 << 32 | write,
            text,
            4,
            unknown,
        ),
        (
            "turning the machine off",
            Call::PowerOff.number(),
            0,
            0,
            Err(Error::Denied),
        ),
    ];
    let mut wrong = 0;
    for &(what, number, address, length, expected) in checks {
        // SAFETY: the only calls that the kernel should accept fill no buffer. If
        // it accepts another one, that is the error this looks for.
        let answer = unsafe { sys::raw(number, address, length, 0) };
        if answer == encode(expected) {
            print!("  ok     ");
        } else {
            print!("  WRONG  ");
            wrong += 1;
        }
        match decode(answer) {
            Some(Ok(value)) => println!("{what}: {value}"),
            Some(Err(error)) => println!("{what}: {}", error.name()),
            None => println!("{what}: {answer:#x}"),
        }
    }
    println!(
        "{} of {} answers are right.",
        checks.len() - wrong,
        checks.len()
    );
    u8::from(wrong > 0)
}
