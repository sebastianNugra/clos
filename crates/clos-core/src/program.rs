//! Programs: where they live in memory, how they start and how they end.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// Addresses that the code and data of a program can use. Everything below stays
/// unmapped, so that using a null pointer is always an error.
pub const IMAGE_START: u64 = 0x40_0000;
pub const IMAGE_END: u64 = 0x4000_0000;
/// Most memory that the code and data of a program can take.
pub const MAX_IMAGE_SIZE: u64 = 8 * 1024 * 1024;

/// The stack grows down from here, far away from the image and next to nothing.
pub const STACK_TOP: u64 = 0x7fff_f000_0000;
pub const STACK_SIZE: u64 = 256 * 1024;

/// Longest text that can be given to a program, in bytes.
pub const MAX_ARGUMENT: usize = 1024;

/// A request to run a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub name: String,
    /// Content of the executable file, not checked yet.
    pub image: Vec<u8>,
    pub argument: String,
}

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// It asked to end, with this code. Zero means success.
    Exited(u8),
    /// The CPU caught it doing something that is not allowed.
    Crashed(Fault),
    /// The operator stopped it.
    Stopped,
}

/// An exception that a program caused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub vector: u64,
    /// Name of the exception.
    pub name: &'static str,
    pub error_code: u64,
    /// The address it tried to use, if the exception is a page fault.
    pub address: Option<u64>,
    /// Address of the instruction.
    pub instruction: u64,
}

impl fmt::Display for Fault {
    /// Says in plain words what the program did.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const PRESENT: u64 = 1 << 0;
        const WRITE: u64 = 1 << 1;
        const EXECUTE: u64 = 1 << 4;
        let Some(address) = self.address else {
            return match self.vector {
                0 => f.write_str("it divided by zero"),
                6 => f.write_str("it used an instruction that does not exist"),
                7 => f.write_str("it used floating point, which CLOS does not offer"),
                13 => f.write_str("it used something that only the kernel may use"),
                _ => write!(f, "it caused the exception: {}", self.name),
            };
        };
        let verb = if self.error_code & EXECUTE != 0 {
            "run"
        } else if self.error_code & WRITE != 0 {
            "write to"
        } else {
            "read"
        };
        let memory = if self.error_code & PRESENT != 0 {
            "protected memory"
        } else {
            "memory that does not exist"
        };
        write!(f, "it tried to {verb} {memory} at {address:#x}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faults_are_explained() {
        let fault = |vector, error_code, address| {
            let fault = Fault {
                vector,
                name: "alignment check",
                error_code,
                address,
                instruction: IMAGE_START,
            };
            format!("{fault}")
        };
        assert_eq!(
            fault(14, 0x5, Some(0xffff_ffff_8000_0000)),
            "it tried to read protected memory at 0xffffffff80000000"
        );
        assert_eq!(
            fault(14, 0x6, Some(0x10)),
            "it tried to write to memory that does not exist at 0x10"
        );
        assert_eq!(
            fault(14, 0x15, Some(0x1000)),
            "it tried to run protected memory at 0x1000"
        );
        assert!(fault(13, 0, None).contains("only the kernel"));
        assert!(fault(17, 0, None).contains("alignment check"));
    }
}
