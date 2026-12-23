//! Server-sent events: how answers arrive piece by piece.

use alloc::string::String;
use alloc::vec::Vec;

/// Most bytes that a single event can have.
const MAX_EVENT: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventTooLarge;

/// Collects received bytes and gives the data of each complete event.
#[derive(Default)]
pub struct Events {
    line: Vec<u8>,
    data: String,
    has_data: bool,
}

impl Events {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, EventTooLarge> {
        let mut events = Vec::new();
        for &byte in bytes {
            if byte != b'\n' {
                self.line.push(byte);
                if self.line.len() + self.data.len() > MAX_EVENT {
                    return Err(EventTooLarge);
                }
                continue;
            }
            let line = core::mem::take(&mut self.line);
            let line = String::from_utf8_lossy(&line);
            let line = line.strip_suffix('\r').unwrap_or(&line);
            if line.is_empty() {
                let data = core::mem::take(&mut self.data);
                if core::mem::take(&mut self.has_data) {
                    events.push(data);
                }
            } else if let Some(value) = line.strip_prefix("data:") {
                if self.has_data {
                    self.data.push('\n');
                }
                self.has_data = true;
                self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
            }
            // The other fields repeat what the data says, or are comments.
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_found_wherever_the_data_is_cut() {
        let stream = "event: a\r\ndata: {\"x\":\"ñ\"}\r\n\r\n: comment\n\ndata:one\ndata: two\n\ndata: unfinished";
        for size in 1..stream.len() {
            let mut events = Events::default();
            let found: Vec<String> = stream
                .as_bytes()
                .chunks(size)
                .flat_map(|part| events.push(part).unwrap())
                .collect();
            assert_eq!(found, ["{\"x\":\"ñ\"}", "one\ntwo"], "in pieces of {size}");
        }
    }

    #[test]
    fn endless_events_are_refused() {
        let mut events = Events::default();
        assert_eq!(events.push(&vec![b'a'; MAX_EVENT + 1]), Err(EventTooLarge));
    }
}
