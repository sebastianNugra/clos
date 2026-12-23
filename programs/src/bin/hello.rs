//! The first program of CLOS: says where it runs.

#![no_std]
#![no_main]

use core::arch::asm;

use clos_programs::{entry, heap, println, sys};

// It allocates nothing, but the library that it shares with others could.
heap!(16);
entry!(main);

fn main(argument: &str) -> u8 {
    println!("Hello from user mode!");
    println!("This program runs in ring {}.", privilege_level());
    let mut buffer = [0; 32];
    match (sys::version(&mut buffer), sys::uptime_ms()) {
        (Ok(version), Ok(uptime)) => {
            println!("CLOS {version} has been running for {} s.", uptime / 1000);
        }
        (Err(error), _) | (_, Err(error)) => {
            println!("CLOS did not answer: {}", error.name());
            return 1;
        }
    }
    if !argument.is_empty() {
        println!("You said: {argument}");
    }
    0
}

/// The CPU keeps the current privilege level in the lowest bits of `cs`.
fn privilege_level() -> u16 {
    let selector: u16;
    // SAFETY: only reads a register.
    unsafe { asm!("mov {0:x}, cs", out(reg) selector, options(nomem, nostack)) };
    selector & 0b11
}
