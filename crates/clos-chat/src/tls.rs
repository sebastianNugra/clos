//! Encrypted connections to servers whose identity has been verified.
//!
//! `rustls` implements the protocol and checks certificates against the root
//! authorities that Mozilla trusts. This module moves the data.

use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use alloc::{format, vec};
use core::fmt;
use core::time::Duration;

use rustls::client::UnbufferedClientConnection;
use rustls::pki_types::{ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus};
use rustls::{ClientConfig, RootCertStore};

/// An unencrypted connection.
pub trait Transport {
    /// Waits for data and returns how much there is. Zero means that the other
    /// side ended the connection.
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, String>;
    fn send(&mut self, data: &[u8]) -> Result<(), String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TlsError {
    Transport(String),
    /// The server is not who it should be, or it did not follow the protocol.
    Protocol(String),
}

impl fmt::Display for TlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TlsError::Transport(problem) => write!(f, "the connection failed: {problem}"),
            TlsError::Protocol(problem) => {
                write!(f, "the connection is not secure: {problem}")
            }
        }
    }
}

/// Always answers with the time at which the connection was started, which is
/// all that checking certificates needs.
#[derive(Debug)]
struct FixedTime(UnixTime);

impl TimeProvider for FixedTime {
    fn current_time(&self) -> Option<UnixTime> {
        Some(self.0)
    }
}

/// Settings for connections: protocol versions, algorithms and authorities.
/// `extra_root` adds an authority in DER format, for tests.
pub fn configuration(
    unix_time: u64,
    extra_root: Option<&'static [u8]>,
) -> Result<Arc<ClientConfig>, TlsError> {
    let mut roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    if let Some(root) = extra_root {
        roots.add(root.into()).map_err(protocol)?;
    }
    let time = FixedTime(UnixTime::since_unix_epoch(Duration::from_secs(unix_time)));
    let provider = Arc::new(rustls_rustcrypto::provider());
    let mut config = ClientConfig::builder_with_details(provider, Arc::new(time))
        .with_safe_default_protocol_versions()
        .map_err(protocol)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

fn protocol(error: rustls::Error) -> TlsError {
    use rustls::{CertificateError as Problem, Error};
    let known = match &error {
        Error::InvalidCertificate(Problem::Expired | Problem::ExpiredContext { .. }) => {
            "the certificate of the server has expired"
        }
        Error::InvalidCertificate(Problem::NotValidYet | Problem::NotValidYetContext { .. }) => {
            "the certificate of the server is not valid yet, or the clock is wrong"
        }
        Error::InvalidCertificate(Problem::UnknownIssuer) => {
            "no known authority vouches for the server"
        }
        Error::InvalidCertificate(
            Problem::NotValidForName | Problem::NotValidForNameContext { .. },
        ) => "the certificate belongs to another server",
        _ => return TlsError::Protocol(error.to_string()),
    };
    TlsError::Protocol(known.to_string())
}

/// Largest TLS record, with some room for its overhead.
const RECORD: usize = 16 * 1024 + 512;

/// An encrypted connection.
pub struct Connection<T> {
    transport: T,
    session: UnbufferedClientConnection,
    /// Received data that has not been processed yet.
    incoming: Vec<u8>,
    /// Decrypted data that has not been read yet.
    ready: Vec<u8>,
    closed: bool,
}

/// What to do after processing a step of the protocol.
enum Step {
    Again,
    NeedData,
    CanWrite,
}

impl<T: Transport> Connection<T> {
    /// Connects and verifies that the server really is `host`.
    pub fn open(transport: T, config: Arc<ClientConfig>, host: &str) -> Result<Self, TlsError> {
        let name = ServerName::try_from(host.to_string())
            .map_err(|_| TlsError::Protocol(format!("{host} is not a valid name")))?;
        let mut connection = Self {
            transport,
            session: UnbufferedClientConnection::new(config, name).map_err(protocol)?,
            incoming: Vec::new(),
            ready: Vec::new(),
            closed: false,
        };
        loop {
            match connection.step(None)? {
                Step::Again => {}
                Step::CanWrite => return Ok(connection),
                Step::NeedData => connection.fill()?,
            }
            if connection.closed {
                return Err(TlsError::Protocol("the server refused".to_string()));
            }
        }
    }

    /// Encrypts and sends data.
    pub fn write_all(&mut self, data: &[u8]) -> Result<(), TlsError> {
        for part in data.chunks(RECORD / 2) {
            loop {
                match self.step(Some(part))? {
                    Step::CanWrite => break,
                    Step::Again => {}
                    Step::NeedData => self.fill()?,
                }
                if self.closed {
                    return Err(TlsError::Transport("closed by the server".to_string()));
                }
            }
        }
        Ok(())
    }

    /// Waits for decrypted data. Returns an empty vector at the end.
    pub fn read(&mut self) -> Result<Vec<u8>, TlsError> {
        while self.ready.is_empty() && !self.closed {
            if !matches!(self.step(None)?, Step::Again) && self.ready.is_empty() {
                self.fill()?;
            }
        }
        Ok(core::mem::take(&mut self.ready))
    }

    fn fill(&mut self) -> Result<(), TlsError> {
        let start = self.incoming.len();
        self.incoming.resize(start + 4096, 0);
        let received = self
            .transport
            .receive(&mut self.incoming[start..])
            .map_err(TlsError::Transport)?;
        self.incoming.truncate(start + received);
        if received == 0 {
            // Without a proper goodbye the data could have been cut short.
            return Err(TlsError::Transport("it ended unexpectedly".to_string()));
        }
        Ok(())
    }

    /// Advances the protocol. Sends `data` if the connection is ready for it, and
    /// only then answers [`Step::CanWrite`].
    fn step(&mut self, data: Option<&[u8]>) -> Result<Step, TlsError> {
        let mut outgoing = Vec::new();
        let UnbufferedStatus {
            mut discard, state, ..
        } = self.session.process_tls_records(&mut self.incoming);
        let step = match state.map_err(protocol)? {
            ConnectionState::ReadTraffic(mut traffic) => {
                while let Some(record) = traffic.next_record() {
                    let record = record.map_err(protocol)?;
                    discard += record.discard;
                    self.ready.extend_from_slice(record.payload);
                }
                Step::Again
            }
            ConnectionState::EncodeTlsData(mut encoder) => {
                outgoing.resize(RECORD, 0);
                let length = match encoder.encode(&mut outgoing) {
                    Ok(length) => length,
                    Err(EncodeError::InsufficientSize(needed)) => {
                        outgoing.resize(needed.required_size, 0);
                        encoder.encode(&mut outgoing).map_err(encoding)?
                    }
                    Err(error) => return Err(encoding(error)),
                };
                outgoing.truncate(length);
                Step::Again
            }
            ConnectionState::TransmitTlsData(transmit) => {
                // Everything encoded so far has already been sent.
                transmit.done();
                Step::Again
            }
            ConnectionState::WriteTraffic(mut traffic) => {
                if let Some(data) = data {
                    outgoing.resize(data.len() + 512, 0);
                    let length = traffic
                        .encrypt(data, &mut outgoing)
                        .map_err(|error: EncryptError| TlsError::Protocol(error.to_string()))?;
                    outgoing.truncate(length);
                }
                Step::CanWrite
            }
            ConnectionState::BlockedHandshake => Step::NeedData,
            ConnectionState::PeerClosed | ConnectionState::Closed => {
                self.closed = true;
                Step::Again
            }
            _ => return Err(TlsError::Protocol("unexpected state".to_string())),
        };
        self.incoming.drain(..discard);
        if !outgoing.is_empty() {
            self.transport
                .send(&outgoing)
                .map_err(TlsError::Transport)?;
        }
        Ok(step)
    }
}

fn encoding(error: EncodeError) -> TlsError {
    TlsError::Protocol(error.to_string())
}
