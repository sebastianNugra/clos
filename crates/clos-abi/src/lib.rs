//! The contract between CLOS and its programs.
//!
//! A program asks for something with `int 0x80`. The number of the call goes in
//! `rax` and its arguments in `rdi`, `rsi` and `rdx`. The answer comes back in
//! `rax`, and every other register keeps its value. See [`encode`] for how the
//! answer tells results from errors.
//!
//! A program starts at its ELF entry point with an aligned stack, the address of
//! its argument in `rdi`, the length of it in `rsi` and zero in the other
//! registers. It cannot use floating point or vector instructions.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

/// Interrupt vector of system calls.
pub const VECTOR: u8 = 0x80;

/// Most bytes that one call can write.
pub const MAX_WRITE: usize = 4096;

/// What a program can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Call {
    /// `exit(code)`: ends the program. Only the lowest 8 bits of the code count.
    Exit = 0,
    /// `write(address, length)`: shows UTF-8 text on the terminal and returns
    /// its length.
    Write = 1,
    /// `uptime()`: returns the milliseconds since boot.
    Uptime = 2,
    /// `version(address, length)`: stores the version of CLOS as text in a
    /// buffer and returns the length of the text.
    Version = 3,
    /// `power_off()`: turns the machine off. The policy denies it to programs.
    PowerOff = 4,
}

impl Call {
    pub const ALL: [Call; 5] = [
        Call::Exit,
        Call::Write,
        Call::Uptime,
        Call::Version,
        Call::PowerOff,
    ];

    pub const fn number(self) -> u64 {
        self as u64
    }

    pub fn from_number(number: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|call| call.number() == number)
    }
}

/// Why a call was refused. Nothing happened in that case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Error {
    UnknownCall = 1,
    /// The program has no such memory, or may not use it in this way.
    BadAddress = 2,
    /// More than the call accepts, or less than it needs.
    BadLength = 3,
    /// Not valid UTF-8.
    BadText = 4,
    /// The security policy does not allow it.
    Denied = 5,
}

impl Error {
    pub const ALL: [Error; 5] = [
        Error::UnknownCall,
        Error::BadAddress,
        Error::BadLength,
        Error::BadText,
        Error::Denied,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Error::UnknownCall => "unknown call",
            Error::BadAddress => "bad address",
            Error::BadLength => "bad length",
            Error::BadText => "bad text",
            Error::Denied => "denied",
        }
    }
}

/// Puts an answer into a register. Errors are negative numbers.
pub const fn encode(answer: Result<u64, Error>) -> u64 {
    match answer {
        Ok(value) => value & !(1 << 63),
        Err(error) => (error as u64).wrapping_neg(),
    }
}

/// Reads an answer from a register. `None` means that CLOS never gives it.
pub fn decode(register: u64) -> Option<Result<u64, Error>> {
    if register >> 63 == 0 {
        return Some(Ok(register));
    }
    Error::ALL
        .into_iter()
        .find(|&error| encode(Err(error)) == register)
        .map(Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_survive_the_register() {
        for value in [0, 1, 4096, u64::MAX >> 1] {
            assert_eq!(decode(encode(Ok(value))), Some(Ok(value)));
        }
        for error in Error::ALL {
            assert!((encode(Err(error)) as i64) < 0);
            assert_eq!(decode(encode(Err(error))), Some(Err(error)));
        }
        assert_eq!(decode(1 << 63), None);
    }

    #[test]
    fn only_listed_calls_have_a_number() {
        for (number, call) in Call::ALL.into_iter().enumerate() {
            assert_eq!(Call::from_number(number as u64), Some(call));
        }
        for number in [Call::ALL.len() as u64, 1 << 32, u64::MAX] {
            assert_eq!(Call::from_number(number), None);
        }
    }
}
