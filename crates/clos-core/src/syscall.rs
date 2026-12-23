//! Answers the system calls of programs.
//!
//! Everything in a request is untrusted. Numbers and lengths are checked here,
//! the security policy is applied before anything is done, and memory is only
//! reached through [`ProgramMemory`], which refuses what is not the program's.

use alloc::string::String;
use alloc::vec;

use clos_abi::{Call, Error, MAX_WRITE, encode};

use crate::security::{Capability, Decision, Subject, decide};

/// What a program asks for, as found in its registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub number: u64,
    pub arguments: [u64; 3],
}

/// The memory of the program that makes a call.
pub trait ProgramMemory {
    /// Copies from the program. Fails without copying anything unless the
    /// program itself could read all of it.
    fn read(&self, address: u64, buffer: &mut [u8]) -> Result<(), Error>;
    /// Copies to the program. Fails without copying anything unless the program
    /// itself could write to all of it.
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Error>;
}

/// The rest of the system, as far as programs can use it.
pub trait Services {
    fn print(&mut self, text: &str);
    fn uptime_ms(&self) -> u64;
    fn version(&self) -> &str;
    /// The policy denied something to the program.
    fn report_denial(&mut self, capability: Capability);
}

/// What happens to the program after a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// It goes on, with this value in its result register.
    Continue(u64),
    Exit(u8),
}

/// Handles the calls of one run of a program.
#[derive(Default)]
pub struct Handler {
    /// Denials that were reported. Each one is reported once, so that a program
    /// cannot flood the audit log.
    denied: [bool; Capability::ALL.len()],
}

impl Handler {
    pub fn handle(
        &mut self,
        request: Request,
        memory: &mut dyn ProgramMemory,
        services: &mut dyn Services,
    ) -> Next {
        if request.number == Call::Exit.number() {
            return Next::Exit(request.arguments[0] as u8);
        }
        Next::Continue(encode(self.answer(request, memory, services)))
    }

    fn answer(
        &mut self,
        request: Request,
        memory: &mut dyn ProgramMemory,
        services: &mut dyn Services,
    ) -> Result<u64, Error> {
        let call = Call::from_number(request.number).ok_or(Error::UnknownCall)?;
        self.authorize(call, services)?;
        let [address, length, _] = request.arguments;
        match call {
            Call::Write => write(address, length, memory, services),
            Call::Uptime => Ok(services.uptime_ms()),
            Call::Version => version(address, length, memory, services),
            // `handle` deals with the first one. The policy already refused the
            // second. Never do it, even if the policy changes and this does not.
            Call::Exit | Call::PowerOff => Err(Error::Denied),
        }
    }

    fn authorize(&mut self, call: Call, services: &mut dyn Services) -> Result<(), Error> {
        let Some(capability) = needed(call) else {
            return Ok(());
        };
        match decide(Subject::Program, capability) {
            Decision::Allow => Ok(()),
            // Programs have no way to ask the operator yet.
            Decision::Confirm | Decision::Deny => {
                if !core::mem::replace(&mut self.denied[capability as usize], true) {
                    services.report_denial(capability);
                }
                Err(Error::Denied)
            }
        }
    }
}

/// What a program needs to be allowed to do for each call.
const fn needed(call: Call) -> Option<Capability> {
    match call {
        // A program can always end itself.
        Call::Exit => None,
        Call::Write => Some(Capability::UseTerminal),
        Call::Uptime | Call::Version => Some(Capability::ReadSystemInfo),
        Call::PowerOff => Some(Capability::ControlPower),
    }
}

fn write(
    address: u64,
    length: u64,
    memory: &dyn ProgramMemory,
    services: &mut dyn Services,
) -> Result<u64, Error> {
    let length = usize::try_from(length)
        .ok()
        .filter(|&length| length <= MAX_WRITE)
        .ok_or(Error::BadLength)?;
    let mut bytes = vec![0; length];
    memory.read(address, &mut bytes)?;
    let text = core::str::from_utf8(&bytes).map_err(|_| Error::BadText)?;
    // Control characters could move the cursor or hide text on a terminal.
    let text: String = text
        .chars()
        .map(|character| match character {
            '\n' | '\t' => character,
            control if control.is_control() => ' ',
            character => character,
        })
        .collect();
    services.print(&text);
    Ok(length as u64)
}

fn version(
    address: u64,
    length: u64,
    memory: &mut dyn ProgramMemory,
    services: &dyn Services,
) -> Result<u64, Error> {
    let version = services.version().as_bytes();
    let needed = version.len() as u64;
    if length < needed {
        return Err(Error::BadLength);
    }
    memory.write(address, version)?;
    Ok(needed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clos_abi::decode;

    const BASE: u64 = 0x40_0000;

    /// Memory of a program: some bytes that it may read, and may write to from
    /// `writable_from` on.
    struct Memory {
        bytes: Vec<u8>,
        writable_from: usize,
    }

    impl Memory {
        fn range(&self, address: u64, length: usize) -> Result<core::ops::Range<usize>, Error> {
            let start = address.checked_sub(BASE).ok_or(Error::BadAddress)? as usize;
            let end = start.checked_add(length).ok_or(Error::BadAddress)?;
            (end <= self.bytes.len())
                .then_some(start..end)
                .ok_or(Error::BadAddress)
        }
    }

    impl ProgramMemory for Memory {
        fn read(&self, address: u64, buffer: &mut [u8]) -> Result<(), Error> {
            let range = self.range(address, buffer.len())?;
            buffer.copy_from_slice(&self.bytes[range]);
            Ok(())
        }

        fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Error> {
            let range = self.range(address, data.len())?;
            if range.start < self.writable_from {
                return Err(Error::BadAddress);
            }
            self.bytes[range].copy_from_slice(data);
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeServices {
        printed: String,
        denials: Vec<Capability>,
    }

    impl Services for FakeServices {
        fn print(&mut self, text: &str) {
            self.printed.push_str(text);
        }

        fn uptime_ms(&self) -> u64 {
            1234
        }

        fn version(&self) -> &str {
            "0.2.0"
        }

        fn report_denial(&mut self, capability: Capability) {
            self.denials.push(capability);
        }
    }

    struct Setup {
        handler: Handler,
        memory: Memory,
        services: FakeServices,
    }

    impl Setup {
        fn new(bytes: &[u8]) -> Self {
            Self {
                handler: Handler::default(),
                memory: Memory {
                    bytes: bytes.to_vec(),
                    writable_from: 0,
                },
                services: FakeServices::default(),
            }
        }

        fn raw(&mut self, number: u64, address: u64, length: u64) -> Next {
            let request = Request {
                number,
                arguments: [address, length, 0],
            };
            self.handler
                .handle(request, &mut self.memory, &mut self.services)
        }

        fn call(&mut self, call: Call, address: u64, length: u64) -> Result<u64, Error> {
            match self.raw(call.number(), address, length) {
                Next::Continue(register) => decode(register).unwrap(),
                next => panic!("{next:?}"),
            }
        }
    }

    #[test]
    fn text_reaches_the_terminal() {
        let mut setup = Setup::new("¡Hola, CLOS!\n".as_bytes());
        assert_eq!(setup.call(Call::Write, BASE, 14), Ok(14));
        assert_eq!(setup.services.printed, "¡Hola, CLOS!\n");
        assert_eq!(setup.call(Call::Write, BASE, 0), Ok(0));
    }

    #[test]
    fn text_is_checked_before_anything_is_shown() {
        let mut setup = Setup::new(b"good\xff\xfe");
        for (address, length, error) in [
            (BASE, 6, Error::BadText),
            (BASE, 7, Error::BadAddress),
            (BASE - 1, 2, Error::BadAddress),
            (0, 1, Error::BadAddress),
            (u64::MAX, 4, Error::BadAddress),
            (BASE, MAX_WRITE as u64 + 1, Error::BadLength),
            (BASE, u64::MAX, Error::BadLength),
        ] {
            assert_eq!(setup.call(Call::Write, address, length), Err(error));
        }
        assert_eq!(setup.services.printed, "");
    }

    #[test]
    fn programs_cannot_control_the_terminal() {
        let mut setup = Setup::new(b"a\x1b[2Jb\rc\x08\td\n");
        let length = setup.memory.bytes.len() as u64;
        assert_eq!(setup.call(Call::Write, BASE, length), Ok(length));
        assert_eq!(setup.services.printed, "a [2Jb c \td\n");
    }

    #[test]
    fn information_is_stored_only_where_the_program_can_write() {
        let mut setup = Setup::new(&[b'-'; 16]);
        setup.memory.writable_from = 8;
        assert_eq!(setup.call(Call::Version, BASE + 8, 8), Ok(5));
        assert_eq!(setup.memory.bytes, b"--------0.2.0---");
        for (address, length, error) in [
            (BASE + 8, 4, Error::BadLength),
            (BASE, 8, Error::BadAddress),
            (BASE + 12, 8, Error::BadAddress),
            (0xffff_ffff_8000_0000, 8, Error::BadAddress),
        ] {
            assert_eq!(setup.call(Call::Version, address, length), Err(error));
        }
        assert_eq!(setup.memory.bytes, b"--------0.2.0---");
        assert_eq!(setup.call(Call::Uptime, 0, 0), Ok(1234));
    }

    #[test]
    fn unknown_calls_do_nothing() {
        let mut setup = Setup::new(b"text");
        for number in [5, 99, 1 << 32 | 1, u64::MAX] {
            let expected = Next::Continue(encode(Err(Error::UnknownCall)));
            assert_eq!(setup.raw(number, BASE, 4), expected);
        }
        assert_eq!(setup.services.printed, "");
    }

    #[test]
    fn denials_are_reported_once() {
        let mut setup = Setup::new(b"");
        for _ in 0..1000 {
            assert_eq!(setup.call(Call::PowerOff, 0, 0), Err(Error::Denied));
        }
        assert_eq!(setup.services.denials, [Capability::ControlPower]);
    }

    #[test]
    fn exit_keeps_eight_bits_of_the_code() {
        let mut setup = Setup::new(b"");
        assert_eq!(setup.raw(0, 3, 0), Next::Exit(3));
        assert_eq!(setup.raw(0, 256, 0), Next::Exit(0));
        assert_eq!(setup.raw(0, u64::MAX, 0), Next::Exit(255));
    }
}
