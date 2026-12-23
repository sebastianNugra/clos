//! Answers the system calls of programs.
//!
//! Everything in a request is untrusted. Numbers and lengths are checked here,
//! the security policy is applied before anything is done, and memory is only
//! reached through [`ProgramMemory`], which refuses what is not the program's.

use alloc::string::String;
use alloc::vec;

use alloc::vec::Vec;

use clos_abi::{Call, Error, MAX_LINE, MAX_WRITE, encode};

use crate::grants::{Credential, Grants};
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
    /// Fails without a good source of randomness.
    fn random(&mut self, buffer: &mut [u8]) -> Result<(), Error>;
    fn unix_time(&self) -> Option<u64>;
    fn columns(&self) -> usize;
    fn credential(&self, which: Credential) -> Option<&[u8]>;
    /// Like the operations below, answers `None` until it is done, and is asked
    /// again later.
    fn read_line(&mut self, hidden: bool) -> Option<String>;
    fn connect(&mut self, host: &str) -> Option<Result<(), Error>>;
    fn send(&mut self, data: &[u8]) -> Option<Result<usize, Error>>;
    fn receive(&mut self, buffer: &mut [u8]) -> Option<Result<usize, Error>>;
    fn disconnect(&mut self);
    /// The policy denied something to the program.
    fn report_denial(&mut self, capability: Capability);
}

/// What happens to the program after a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// It goes on, with this value in its result register.
    Continue(u64),
    /// The answer is not there yet. The same request has to be handled again.
    Wait,
    Exit(u8),
}

/// Handles the calls of one run of a program.
#[derive(Default)]
pub struct Handler {
    /// Denials that were reported. Each one is reported once, so that a program
    /// cannot flood the audit log.
    denied: [bool; Capability::ALL.len()],
    grants: Grants,
}

impl Handler {
    pub fn new(grants: Grants) -> Self {
        Self {
            denied: Default::default(),
            grants,
        }
    }

    pub fn handle(
        &mut self,
        request: Request,
        memory: &mut dyn ProgramMemory,
        services: &mut dyn Services,
    ) -> Next {
        if request.number == Call::Exit.number() {
            return Next::Exit(request.arguments[0] as u8);
        }
        match self.answer(request, memory, services) {
            Ok(Some(value)) => Next::Continue(encode(Ok(value))),
            Ok(None) => Next::Wait,
            Err(error) => Next::Continue(encode(Err(error))),
        }
    }

    fn answer(
        &mut self,
        request: Request,
        memory: &mut dyn ProgramMemory,
        services: &mut dyn Services,
    ) -> Result<Option<u64>, Error> {
        let call = Call::from_number(request.number).ok_or(Error::UnknownCall)?;
        self.authorize(call, services)?;
        let [address, length, option] = request.arguments;
        match call {
            Call::Write => write(address, length, memory, services).map(Some),
            Call::Uptime => Ok(Some(services.uptime_ms())),
            Call::Version => version(address, length, memory, services).map(Some),
            Call::Random => {
                let mut bytes = vec![0; checked_length(length)?];
                services.random(&mut bytes)?;
                memory.write(address, &bytes)?;
                Ok(Some(length))
            }
            Call::Time => services.unix_time().map(Some).ok_or(Error::NotAvailable),
            Call::Columns => Ok(Some(services.columns() as u64)),
            Call::ReadLine => {
                if length < MAX_LINE as u64 {
                    return Err(Error::BadLength);
                }
                let Some(line) = services.read_line(option != 0) else {
                    return Ok(None);
                };
                let line = &line[..line.floor_char_boundary(MAX_LINE)];
                memory.write(address, line.as_bytes())?;
                Ok(Some(line.len() as u64))
            }
            Call::Credential => {
                let Some(which) = self.grants.credential else {
                    return Err(self.deny(Capability::UseCredentials, services));
                };
                let key = services.credential(which).ok_or(Error::NotAvailable)?;
                if length < key.len() as u64 {
                    return Err(Error::BadLength);
                }
                memory.write(address, key)?;
                Ok(Some(key.len() as u64))
            }
            Call::Connect => {
                let name = read_bytes(address, length, memory)?;
                let name = core::str::from_utf8(&name).map_err(|_| Error::BadText)?;
                if self.grants.host.as_deref() != Some(name) {
                    return Err(self.deny(Capability::UseNetwork, services));
                }
                Ok(services.connect(name).transpose()?.map(|()| 0))
            }
            Call::Send => {
                let data = read_bytes(address, length, memory)?;
                let sent = services.send(&data).transpose()?;
                Ok(sent.map(|length| length as u64))
            }
            Call::Receive => {
                let mut buffer = vec![0; checked_length(length)?];
                // Without room, a length of zero would look like the end.
                if buffer.is_empty() {
                    return Err(Error::BadLength);
                }
                let Some(received) = services.receive(&mut buffer).transpose()? else {
                    return Ok(None);
                };
                memory.write(address, &buffer[..received])?;
                Ok(Some(received as u64))
            }
            Call::Disconnect => {
                services.disconnect();
                Ok(Some(0))
            }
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
            Decision::Confirm | Decision::Deny => Err(self.deny(capability, services)),
        }
    }

    fn deny(&mut self, capability: Capability, services: &mut dyn Services) -> Error {
        if !core::mem::replace(&mut self.denied[capability as usize], true) {
            services.report_denial(capability);
        }
        Error::Denied
    }
}

/// What a program needs to be allowed to do for each call.
const fn needed(call: Call) -> Option<Capability> {
    match call {
        // A program can always end itself.
        Call::Exit => None,
        Call::Write | Call::Columns | Call::ReadLine => Some(Capability::UseTerminal),
        // Randomness says nothing about the system and changes nothing.
        Call::Random => None,
        Call::Uptime | Call::Version | Call::Time => Some(Capability::ReadSystemInfo),
        Call::Credential => Some(Capability::UseCredentials),
        Call::Connect | Call::Send | Call::Receive | Call::Disconnect => {
            Some(Capability::UseNetwork)
        }
        Call::PowerOff => Some(Capability::ControlPower),
    }
}

fn write(
    address: u64,
    length: u64,
    memory: &dyn ProgramMemory,
    services: &mut dyn Services,
) -> Result<u64, Error> {
    let bytes = read_bytes(address, length, memory)?;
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
    Ok(length)
}

fn checked_length(length: u64) -> Result<usize, Error> {
    usize::try_from(length)
        .ok()
        .filter(|&length| length <= MAX_WRITE)
        .ok_or(Error::BadLength)
}

fn read_bytes(address: u64, length: u64, memory: &dyn ProgramMemory) -> Result<Vec<u8>, Error> {
    let mut bytes = vec![0; checked_length(length)?];
    memory.read(address, &mut bytes)?;
    Ok(bytes)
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
        /// Whether slow operations are done.
        ready: bool,
        hosts: Vec<String>,
        sent: Vec<u8>,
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

        fn random(&mut self, buffer: &mut [u8]) -> Result<(), Error> {
            buffer.fill(b'?');
            self.ready.then_some(()).ok_or(Error::NotAvailable)
        }

        fn unix_time(&self) -> Option<u64> {
            self.ready.then_some(99)
        }

        fn columns(&self) -> usize {
            80
        }

        fn credential(&self, which: Credential) -> Option<&[u8]> {
            (which == Credential::Anthropic).then_some(b"key")
        }

        fn read_line(&mut self, hidden: bool) -> Option<String> {
            self.ready.then(|| format!("line {hidden}"))
        }

        fn connect(&mut self, host: &str) -> Option<Result<(), Error>> {
            self.hosts.push(host.into());
            self.ready.then_some(Ok(()))
        }

        fn send(&mut self, data: &[u8]) -> Option<Result<usize, Error>> {
            self.sent.extend(&data[..data.len().min(3)]);
            self.ready.then_some(Ok(data.len().min(3)))
        }

        fn receive(&mut self, buffer: &mut [u8]) -> Option<Result<usize, Error>> {
            buffer[..2].copy_from_slice(b"ok");
            self.ready.then_some(Ok(2))
        }

        fn disconnect(&mut self) {
            self.hosts.clear();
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
        for number in [Call::ALL.len() as u64, 99, 1 << 32 | 1, u64::MAX] {
            let expected = Next::Continue(encode(Err(Error::UnknownCall)));
            assert_eq!(setup.raw(number, BASE, 4), expected);
        }
        assert_eq!(setup.services.printed, "");
    }

    fn chat_program(bytes: &[u8]) -> Setup {
        let mut setup = Setup::new(bytes);
        setup.handler = Handler::new(crate::grants::grants("claude", ""));
        setup
    }

    #[test]
    fn slow_calls_are_asked_again_until_they_are_done() {
        let mut setup = chat_program(b"api.anthropic.com");
        let calls = [(Call::Connect, 17), (Call::Receive, 4), (Call::Send, 5)];
        for (call, length) in calls {
            setup.services.ready = false;
            assert_eq!(
                setup.raw(call.number(), BASE, length),
                Next::Wait,
                "{call:?}"
            );
            setup.services.ready = true;
            assert!(matches!(
                setup.raw(call.number(), BASE, length),
                Next::Continue(_)
            ));
        }
    }

    #[test]
    fn programs_reach_their_own_server_only() {
        let mut setup = chat_program(b"api.anthropic.comapi.openai.com");
        setup.services.ready = true;
        assert_eq!(setup.call(Call::Connect, BASE, 17), Ok(0));
        for (address, length) in [(BASE + 17, 14), (BASE, 16), (BASE, 0), (BASE, 18)] {
            assert_eq!(
                setup.call(Call::Connect, address, length),
                Err(Error::Denied)
            );
        }
        assert_eq!(setup.services.hosts, ["api.anthropic.com"]);
        assert_eq!(setup.services.denials, [Capability::UseNetwork]);

        let mut other = Setup::new(b"api.anthropic.com");
        assert_eq!(other.call(Call::Connect, BASE, 17), Err(Error::Denied));
        assert!(other.services.hosts.is_empty());
    }

    #[test]
    fn keys_go_to_the_program_they_belong_to() {
        let mut setup = chat_program(&[0; 8]);
        assert_eq!(setup.call(Call::Credential, BASE, 2), Err(Error::BadLength));
        assert_eq!(setup.call(Call::Credential, BASE, 8), Ok(3));
        assert_eq!(&setup.memory.bytes, b"key\0\0\0\0\0");

        let mut missing = Setup::new(&[0; 8]);
        missing.handler = Handler::new(crate::grants::grants("chatgpt", ""));
        assert_eq!(
            missing.call(Call::Credential, BASE, 8),
            Err(Error::NotAvailable)
        );

        let mut other = Setup::new(&[0; 8]);
        assert_eq!(other.call(Call::Credential, BASE, 8), Err(Error::Denied));
        assert_eq!(other.services.denials, [Capability::UseCredentials]);
        assert_eq!(other.memory.bytes, [0; 8]);
    }

    #[test]
    fn input_and_randomness() {
        let mut setup = Setup::new(&[0; MAX_LINE]);
        assert_eq!(setup.call(Call::Random, BASE, 4), Err(Error::NotAvailable));
        assert_eq!(setup.call(Call::Time, 0, 0), Err(Error::NotAvailable));
        setup.services.ready = true;
        assert_eq!(setup.call(Call::ReadLine, BASE, 100), Err(Error::BadLength));
        assert_eq!(setup.call(Call::ReadLine, BASE, MAX_LINE as u64), Ok(10));
        assert!(setup.memory.bytes.starts_with(b"line false\0"));
        assert_eq!(setup.call(Call::Random, BASE, 4), Ok(4));
        assert!(setup.memory.bytes.starts_with(b"????"));
        let too_much = MAX_WRITE as u64 + 1;
        assert_eq!(
            setup.call(Call::Random, BASE, too_much),
            Err(Error::BadLength)
        );
        assert_eq!(setup.call(Call::Receive, BASE, 0), Err(Error::BadLength));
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
