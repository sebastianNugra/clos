//! System calls. `clos_abi` describes them.

use core::arch::asm;

use clos_abi::{Call, Error, MAX_WRITE, VECTOR, decode};

/// Makes a call with any numbers and returns the raw answer.
///
/// # Safety
///
/// If the arguments name a buffer that the kernel fills, nothing else in the
/// program may use that memory.
pub unsafe fn raw(number: u64, first: u64, second: u64) -> u64 {
    let answer;
    // SAFETY: the kernel keeps every register but `rax`, and it only writes to
    // the memory that this function's contract speaks of.
    unsafe {
        asm!(
            "int {vector}",
            vector = const VECTOR,
            inlateout("rax") number => answer,
            in("rdi") first,
            in("rsi") second,
            in("rdx") 0,
        );
    }
    answer
}

/// Makes a call and interprets the answer.
///
/// # Safety
///
/// As for [`raw`].
unsafe fn call(call: Call, first: u64, second: u64) -> Result<u64, Error> {
    // SAFETY: forwarded from this function's contract.
    let answer = unsafe { raw(call.number(), first, second) };
    decode(answer).unwrap_or(Err(Error::UnknownCall))
}

pub fn exit(code: u8) -> ! {
    // SAFETY: this call has no buffer.
    let _ = unsafe { call(Call::Exit, code.into(), 0) };
    unreachable!("the kernel does not come back from this call")
}

/// Shows text on the terminal.
pub fn write(mut text: &str) -> Result<(), Error> {
    while !text.is_empty() {
        let (part, rest) = text.split_at(text.floor_char_boundary(MAX_WRITE));
        // SAFETY: the kernel only reads this buffer.
        unsafe { call(Call::Write, part.as_ptr() as u64, part.len() as u64)? };
        text = rest;
    }
    Ok(())
}

/// Milliseconds since CLOS started.
pub fn uptime_ms() -> Result<u64, Error> {
    // SAFETY: this call has no buffer.
    unsafe { call(Call::Uptime, 0, 0) }
}

/// Stores the version of CLOS in `buffer` and returns it.
pub fn version(buffer: &mut [u8]) -> Result<&str, Error> {
    let (address, length) = (buffer.as_mut_ptr() as u64, buffer.len() as u64);
    // SAFETY: the buffer is borrowed exclusively until the call is over.
    let length = unsafe { call(Call::Version, address, length)? };
    let text = buffer.get(..length as usize).ok_or(Error::BadLength)?;
    core::str::from_utf8(text).map_err(|_| Error::BadText)
}
