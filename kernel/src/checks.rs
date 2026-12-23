//! Checks that run on every boot, and faults provoked on purpose by the test
//! suite to prove that the protections work.

use alloc::vec::Vec;
use core::hint::black_box;

use crate::arch::{timer, traps};
use crate::memory::{frames, paging, physical_to_virtual};

pub type Check = Result<(), &'static str>;

/// The kernel runs on its own page tables, which follow the rules.
pub fn memory_protection() -> Check {
    paging::check()
}

/// Frames and heap blocks are distinct, hold their content and come back.
pub fn memory_allocation() -> Check {
    const PATTERN: u64 = 0x5afe_c105_0bad_f00d;
    let before = frames::stats().available;
    let mut taken = [0u64; 16];
    for (index, slot) in taken.iter_mut().enumerate() {
        *slot = frames::allocate().ok_or("no free frames")?;
        let memory = physical_to_virtual(*slot) as *mut u64;
        // SAFETY: the frame belongs to this function until it is freed.
        unsafe { memory.write_volatile(PATTERN ^ index as u64) };
    }
    for (index, &frame) in taken.iter().enumerate() {
        let memory = physical_to_virtual(frame) as *const u64;
        // SAFETY: as above.
        if unsafe { memory.read_volatile() } != PATTERN ^ index as u64 {
            return Err("a frame lost its content");
        }
        frames::free(frame).map_err(|_| "a frame could not be freed")?;
    }
    if frames::free(taken[0]).is_ok() {
        return Err("a double free went unnoticed");
    }
    if frames::stats().available != before {
        return Err("frames were lost");
    }

    let mut blocks: Vec<Vec<usize>> = (1..64).map(|size| (0..size * 7).collect()).collect();
    blocks.retain(|block| block.len() % 2 == 1);
    blocks.push(black_box((0..5000).collect()));
    let intact = |block: &Vec<usize>| {
        block
            .iter()
            .enumerate()
            .all(|(index, &value)| index == value)
    };
    if blocks.iter().all(intact) {
        Ok(())
    } else {
        Err("the heap lost its content")
    }
}

/// Exceptions reach the kernel and return, and the timer advances.
pub fn interrupts() -> Check {
    let before = traps::breakpoint_count();
    x86_64::instructions::interrupts::int3();
    if traps::breakpoint_count() != before + 1 {
        return Err("a breakpoint was not handled");
    }
    let start = timer::ticks();
    for _ in 0..50_000_000 {
        if timer::ticks() > start + 1 {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err("the timer does not advance")
}

/// Causes the fault named on the kernel command line with `clos.test=`.
pub fn provoke(fault: &str) {
    crate::log!("test", "provoking: {fault}");
    match fault {
        "panic" => panic!("requested by the test suite"),
        "page-fault" => {
            // SAFETY: not sound, on purpose. The page is not mapped, so the CPU
            // stops the access and the kernel reports it.
            unsafe { core::ptr::without_provenance::<u8>(0x10).read_volatile() };
        }
        "write-code" => {
            let code = provoke as fn(&str) as *mut u8;
            // SAFETY: as above, the page is read-only.
            unsafe { code.write_volatile(0xc3) };
        }
        "write-code-alias" => {
            let code = provoke as fn(&str) as usize as u64;
            let physical = paging::translate(code).expect("code is mapped").physical;
            let alias = physical_to_virtual(physical) as *mut u8;
            // SAFETY: as above. The direct map leads to the same code, but it is
            // read-only there too.
            unsafe { alias.write_volatile(0xc3) };
        }
        "execute-data" => {
            const RETURN: u8 = 0xc3;
            let data = Vec::from([RETURN; 16]);
            // SAFETY: as above, the heap is not executable.
            let function: extern "C" fn() = unsafe { core::mem::transmute(data.as_ptr()) };
            function();
        }
        "stack-overflow" => {
            black_box(recurse(black_box(1)));
        }
        "invalid-opcode" => {
            // SAFETY: raises an exception that the kernel treats as fatal.
            unsafe { core::arch::asm!("ud2") };
        }
        _ => {}
    }
    crate::log!("test", "NOT CAUGHT: {fault}");
}

#[allow(unconditional_recursion)]
fn recurse(depth: u64) -> u64 {
    let frame = black_box([depth; 32]);
    recurse(depth + 1) + frame[(depth % 32) as usize]
}
