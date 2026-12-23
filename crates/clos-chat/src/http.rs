//! The part of HTTP/1.1 that talking to one server needs.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Most bytes that the headers of a response can have.
const MAX_HEAD: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// The server does not follow the protocol.
    Malformed,
    TooLarge,
    /// The connection ended before the response did.
    CutShort,
}

impl HttpError {
    pub const fn name(self) -> &'static str {
        match self {
            HttpError::Malformed => "the server sent something that is not HTTP",
            HttpError::TooLarge => "the server sent too much",
            HttpError::CutShort => "the answer was cut short",
        }
    }
}

/// Builds a request. Lines of headers must not contain line breaks, which would
/// let a value add headers of its own.
pub fn request(
    method: &str,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Option<Vec<u8>> {
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: CLOS\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    let lines = 3 + headers.len() + usize::from(!body.is_empty());
    let is_clean =
        head.matches(['\r', '\n']).count() == 2 * lines && !path.contains(char::is_whitespace);
    head.push_str("\r\n");
    is_clean.then(|| [head.as_bytes(), body].concat())
}

/// How the end of the body is recognised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Framing {
    Length(usize),
    Chunked(Chunk),
    /// It goes on until the connection ends.
    UntilEnd,
    Done,
}

/// What comes next in a chunked body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chunk {
    Size,
    Data(usize),
    /// The line break after the data.
    Break,
    /// Headers after the last chunk.
    Trailer,
}

/// Reads a response as it arrives.
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    framing: Option<Framing>,
    buffer: Vec<u8>,
}

impl Default for Response {
    fn default() -> Self {
        Self::new()
    }
}

impl Response {
    pub const fn new() -> Self {
        Self {
            status: 0,
            headers: Vec::new(),
            framing: None,
            buffer: Vec::new(),
        }
    }

    pub fn has_head(&self) -> bool {
        self.framing.is_some()
    }

    pub fn is_complete(&self) -> bool {
        self.framing == Some(Framing::Done)
    }

    /// The value of a header, whose name is given in lower case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find_map(|(other, value)| (other == name).then_some(value.as_str()))
    }

    /// Takes received data and returns the part of the body in it.
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<u8>, HttpError> {
        self.buffer.extend_from_slice(data);
        let mut body = Vec::new();
        while self.advance(&mut body)? {}
        Ok(body)
    }

    /// Has to be called when the connection ends.
    pub fn finish(&mut self) -> Result<(), HttpError> {
        match self.framing {
            Some(Framing::UntilEnd | Framing::Done) => {
                self.framing = Some(Framing::Done);
                Ok(())
            }
            _ => Err(HttpError::CutShort),
        }
    }

    /// Processes the next piece. Returns whether there may be another one.
    fn advance(&mut self, body: &mut Vec<u8>) -> Result<bool, HttpError> {
        let Some(framing) = self.framing else {
            return self.read_head();
        };
        let next = match framing {
            Framing::Done => return Ok(false),
            Framing::UntilEnd => {
                body.append(&mut self.buffer);
                return Ok(false);
            }
            Framing::Length(left) => {
                let taken = self.take_data(left, body);
                match left - taken {
                    0 => Framing::Done,
                    left => Framing::Length(left),
                }
            }
            Framing::Chunked(Chunk::Data(left)) => {
                let taken = self.take_data(left, body);
                Framing::Chunked(match left - taken {
                    0 => Chunk::Break,
                    left => Chunk::Data(left),
                })
            }
            Framing::Chunked(part) => {
                let Some(line) = self.take_line()? else {
                    return Ok(false);
                };
                match part {
                    Chunk::Size => {
                        let digits = line.split(';').next().unwrap_or("").trim();
                        // The sign that the parser would accept is not allowed.
                        let size = usize::from_str_radix(digits, 16)
                            .ok()
                            .filter(|_| !digits.starts_with('+'))
                            .ok_or(HttpError::Malformed)?;
                        Framing::Chunked(if size == 0 {
                            Chunk::Trailer
                        } else {
                            Chunk::Data(size)
                        })
                    }
                    Chunk::Break if line.is_empty() => Framing::Chunked(Chunk::Size),
                    Chunk::Break => return Err(HttpError::Malformed),
                    Chunk::Trailer if line.is_empty() => Framing::Done,
                    Chunk::Trailer | Chunk::Data(_) => framing,
                }
            }
        };
        let waits_for_data = self.buffer.is_empty() && next == framing;
        self.framing = Some(next);
        Ok(!waits_for_data && !self.buffer.is_empty())
    }

    fn take_data(&mut self, limit: usize, body: &mut Vec<u8>) -> usize {
        let length = limit.min(self.buffer.len());
        body.extend(self.buffer.drain(..length));
        length
    }

    fn take_line(&mut self) -> Result<Option<String>, HttpError> {
        let Some(end) = self.buffer.windows(2).position(|pair| pair == b"\r\n") else {
            return if self.buffer.len() > MAX_HEAD {
                Err(HttpError::TooLarge)
            } else {
                Ok(None)
            };
        };
        let line: Vec<u8> = self.buffer.drain(..end + 2).take(end).collect();
        String::from_utf8(line)
            .map(Some)
            .map_err(|_| HttpError::Malformed)
    }

    fn read_head(&mut self) -> Result<bool, HttpError> {
        let Some(end) = self.buffer.windows(4).position(|four| four == b"\r\n\r\n") else {
            return if self.buffer.len() > MAX_HEAD {
                Err(HttpError::TooLarge)
            } else {
                Ok(false)
            };
        };
        let head: Vec<u8> = self.buffer.drain(..end + 4).take(end).collect();
        let head = String::from_utf8(head).map_err(|_| HttpError::Malformed)?;
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|line| line.strip_prefix("HTTP/1."))
            .and_then(|line| line.split(' ').nth(1))
            .filter(|digits| digits.len() == 3)
            .and_then(|digits| digits.parse().ok())
            .ok_or(HttpError::Malformed)?;
        self.headers.clear();
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(HttpError::Malformed)?;
            self.headers
                .push((name.to_ascii_lowercase(), String::from(value.trim())));
        }
        self.status = status;
        self.framing = match status {
            // Not the answer yet, only a sign that it will come.
            100..=199 => None,
            204 | 304 => Some(Framing::Done),
            _ => Some(self.framing_of_body()?),
        };
        Ok(!self.buffer.is_empty())
    }

    fn framing_of_body(&self) -> Result<Framing, HttpError> {
        if let Some(encoding) = self.header("transfer-encoding") {
            return if encoding.eq_ignore_ascii_case("chunked") {
                Ok(Framing::Chunked(Chunk::Size))
            } else {
                Err(HttpError::Malformed)
            };
        }
        match self.header("content-length") {
            Some("0") => Ok(Framing::Done),
            Some(length) => length
                .parse()
                .map(Framing::Length)
                .map_err(|_| HttpError::Malformed),
            None => Ok(Framing::UntilEnd),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds a response in pieces of every size and checks that the result is
    /// always the same.
    fn read(response: &[u8]) -> Result<(u16, Vec<u8>, bool), HttpError> {
        let run = |size: usize| {
            let mut reader = Response::new();
            let mut body = Vec::new();
            for part in response.chunks(size) {
                body.extend(reader.push(part)?);
            }
            Ok((reader.status, body, reader.is_complete()))
        };
        let whole = run(response.len().max(1));
        for size in 1..response.len().min(60) {
            assert_eq!(run(size), whole, "in pieces of {size}");
        }
        whole
    }

    #[test]
    fn bodies_with_a_length() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nA: b\r\n\r\nhello";
        assert_eq!(read(response), Ok((200, b"hello".to_vec(), true)));
        let empty = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(read(empty), Ok((404, vec![], true)));
        let early = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello";
        assert_eq!(read(early), Ok((200, b"hello".to_vec(), false)));
    }

    #[test]
    fn chunked_bodies() {
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
            5;name=x\r\nhello\r\n1\r\n \r\nA\r\n0123456789\r\n0\r\nTrailer: x\r\n\r\n";
        assert_eq!(
            read(response),
            Ok((200, b"hello 0123456789".to_vec(), true))
        );
    }

    #[test]
    fn a_cut_connection_is_noticed() {
        let mut reader = Response::new();
        reader
            .push(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel")
            .unwrap();
        assert_eq!(reader.finish(), Err(HttpError::CutShort));
        let mut reader = Response::new();
        assert_eq!(reader.push(b"HTTP/1.1 200 OK\r\n\r\nabc").unwrap(), b"abc");
        assert!(!reader.is_complete());
        assert_eq!(reader.finish(), Ok(()));
    }

    #[test]
    fn early_hints_are_skipped() {
        let response = b"HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        assert_eq!(read(response), Ok((200, b"ok".to_vec(), true)));
    }

    #[test]
    fn nonsense_is_rejected() {
        for response in [
            &b"SSH-2.0-OpenSSH\r\n\r\n"[..],
            b"HTTP/1.1 abc\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nno colon\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: -5\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n+5\r\nhello\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabc\r\n",
        ] {
            assert_eq!(read(response), Err(HttpError::Malformed));
        }
        let endless = vec![b'a'; MAX_HEAD + 10];
        assert_eq!(Response::new().push(&endless), Err(HttpError::TooLarge));
    }

    #[test]
    fn requests_cannot_be_split() {
        let build = |path, value| request("POST", "a.example", path, &[("X-Key", value)], b"{}");
        let text = String::from_utf8(build("/v1", "abc").unwrap()).unwrap();
        assert!(text.starts_with("POST /v1 HTTP/1.1\r\nHost: a.example\r\n"));
        assert!(text.ends_with("X-Key: abc\r\nContent-Length: 2\r\n\r\n{}"));
        for value in ["a\r\nEvil: 1", "a\nb", "a\rb"] {
            assert_eq!(build("/v1", value), None);
        }
        for path in ["/a b", "/a\r\nEvil: 1"] {
            assert_eq!(build(path, "abc"), None);
        }
    }
}
