//! Connects the logic in `clos-chat` to the system calls.

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;

use clos_abi::{Error, MAX_LINE};
use clos_chat::chat::Host;
use clos_chat::tls::Transport;

use crate::sys;

/// A certificate authority for the boot tests. Normal builds have none.
pub const TEST_ROOT: Option<&[u8]> = include!(concat!(env!("OUT_DIR"), "/test-root.rs"));

/// Called by the cryptography libraries whenever they need random numbers.
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    address: *mut u8,
    length: usize,
) -> Result<(), getrandom::Error> {
    // SAFETY: `getrandom` passes a buffer that can be written to.
    let buffer = unsafe {
        address.write_bytes(0, length);
        core::slice::from_raw_parts_mut(address, length)
    };
    sys::random(buffer).map_err(|_| getrandom::Error::UNSUPPORTED)
}

/// The connection of this program. The kernel keeps one for it.
pub struct Socket(());

impl Transport for Socket {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, String> {
        sys::receive(buffer)
            .map(|received| received.len())
            .map_err(describe)
    }

    fn send(&mut self, mut data: &[u8]) -> Result<(), String> {
        while !data.is_empty() {
            let sent = sys::send(data).map_err(describe)?;
            data = &data[sent..];
        }
        Ok(())
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        sys::disconnect();
    }
}

fn describe(error: Error) -> String {
    match error {
        Error::NotAvailable => "this machine has no network connection".to_string(),
        Error::UnknownHost => "the name of the server cannot be found".to_string(),
        Error::Refused => "the server closed the connection".to_string(),
        Error::TimedOut => "the server does not answer".to_string(),
        Error::Denied => "CLOS does not allow a connection to this server".to_string(),
        error => format!("the network call failed: {}", error.name()),
    }
}

/// CLOS, as far as a program can use it.
pub struct Clos;

impl Host for Clos {
    type Transport = Socket;

    fn print(&mut self, text: &str) {
        let _ = sys::write(text);
    }

    fn read_line(&mut self, hidden: bool) -> Option<String> {
        let mut buffer = vec![0; MAX_LINE].into_boxed_slice();
        let buffer: &mut [u8; MAX_LINE] = (&mut *buffer).try_into().ok()?;
        let line = sys::read_line(buffer, hidden).ok()?.to_string();
        if hidden {
            buffer.fill(0);
        }
        Some(line)
    }

    fn key(&mut self) -> Option<String> {
        let mut buffer = [0; 1024];
        let key = sys::credential(&mut buffer).ok()?;
        let text = core::str::from_utf8(key).ok()?.to_string();
        key.fill(0);
        Some(text)
    }

    fn unix_time(&self) -> Option<u64> {
        sys::unix_time().ok()
    }

    fn columns(&self) -> usize {
        sys::columns().map_or(80, |columns| columns as usize)
    }

    fn connect(&mut self, host: &str) -> Result<Socket, String> {
        sys::connect(host).map_err(describe)?;
        Ok(Socket(()))
    }
}
