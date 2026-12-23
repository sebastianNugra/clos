//! System calls. `clos_abi` describes them.

use core::arch::asm;

use clos_abi::{Call, Error, MAX_LINE, MAX_WRITE, VECTOR, decode};

/// Makes a call with any numbers and returns the raw answer.
///
/// # Safety
///
/// If the arguments name a buffer that the kernel fills, nothing else in the
/// program may use that memory.
pub unsafe fn raw(number: u64, first: u64, second: u64, third: u64) -> u64 {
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
            in("rdx") third,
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
    let answer = unsafe { raw(call.number(), first, second, 0) };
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

/// Makes a call that fills a buffer and returns the filled part.
fn fill(call_: Call, buffer: &mut [u8]) -> Result<&mut [u8], Error> {
    let (address, length) = (buffer.as_mut_ptr() as u64, buffer.len() as u64);
    // SAFETY: the buffer is borrowed exclusively until the call is over.
    let length = unsafe { call(call_, address, length)? };
    buffer.get_mut(..length as usize).ok_or(Error::BadLength)
}

/// Makes a call that only reads a buffer.
fn give(call_: Call, data: &[u8]) -> Result<u64, Error> {
    // SAFETY: the kernel only reads this buffer.
    unsafe { call(call_, data.as_ptr() as u64, data.len() as u64) }
}

/// Fills a buffer with random bytes.
pub fn random(buffer: &mut [u8]) -> Result<(), Error> {
    for part in buffer.chunks_mut(MAX_WRITE) {
        fill(Call::Random, part)?;
    }
    Ok(())
}

/// Seconds since 1970-01-01 in UTC.
pub fn unix_time() -> Result<u64, Error> {
    // SAFETY: this call has no buffer.
    unsafe { call(Call::Time, 0, 0) }
}

/// How many characters fit in a line of the terminal.
pub fn columns() -> Result<u64, Error> {
    // SAFETY: this call has no buffer.
    unsafe { call(Call::Columns, 0, 0) }
}

/// Waits until the operator has typed a line.
pub fn read_line(buffer: &mut [u8; MAX_LINE], hidden: bool) -> Result<&str, Error> {
    let (address, length) = (buffer.as_mut_ptr() as u64, buffer.len() as u64);
    // SAFETY: the buffer is borrowed exclusively until the call is over.
    let answer = unsafe { raw(Call::ReadLine.number(), address, length, hidden.into()) };
    let length = decode(answer).unwrap_or(Err(Error::UnknownCall))?;
    let line = buffer.get(..length as usize).ok_or(Error::BadLength)?;
    core::str::from_utf8(line).map_err(|_| Error::BadText)
}

/// Stores the key that this program may use.
pub fn credential(buffer: &mut [u8]) -> Result<&mut [u8], Error> {
    fill(Call::Credential, buffer)
}

/// Connects to the HTTPS port of a server.
pub fn connect(host: &str) -> Result<(), Error> {
    give(Call::Connect, host.as_bytes()).map(|_| ())
}

/// Sends some of `data` and returns how much of it.
pub fn send(data: &[u8]) -> Result<usize, Error> {
    let part = &data[..data.len().min(MAX_WRITE)];
    give(Call::Send, part).map(|length| length as usize)
}

/// Waits for data. An empty result means that the connection has ended.
pub fn receive(buffer: &mut [u8]) -> Result<&mut [u8], Error> {
    let length = buffer.len().min(MAX_WRITE);
    fill(Call::Receive, &mut buffer[..length])
}

pub fn disconnect() {
    // SAFETY: this call has no buffer.
    let _ = unsafe { call(Call::Disconnect, 0, 0) };
}
