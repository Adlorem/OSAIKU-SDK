//! Downloads a file over HTTPS in parts, for a program that moves the bytes
//! itself. TLS says that the server is the expected one and that nobody on the
//! way read or changed the bytes. It never says that a package may be installed.
#![no_std]
extern crate alloc;
mod provider;
mod response;

pub use osaiku_package::repository::address;

use alloc::{format, string::ToString, sync::Arc, vec, vec::Vec};
use response::Response;
use rustls::{
    client::{Resumption, UnbufferedClientConnection},
    pki_types::{CertificateDer, ServerName, UnixTime},
    time_provider::TimeProvider,
    unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus},
    version::TLS13,
    CertificateError, ClientConfig, RootCertStore,
};

/// Room for one whole TLS record beside the bytes of the next one.
const INCOMING: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The address is not `https://name/path` as repositories write it.
    Address,
    /// A given root is not a certificate.
    Root,
    /// The time is not known, so no certificate can be judged.
    Time,
    /// The certificate is for another server.
    Name,
    /// The certificate is not valid yet, or no longer.
    Date,
    /// The certificate does not come from a given root, or is not the server's.
    Issuer,
    /// The connection could not be made safe, or was changed on the way.
    Tls,
    /// The server answered something else than the asked part, for example a
    /// redirect or the whole file.
    Status(u16),
    /// The answer is not what a file server sends for a part.
    Answer,
    /// The connection ended before the part did.
    Ended,
}
impl From<rustls::Error> for Error {
    fn from(error: rustls::Error) -> Self {
        use CertificateError as C;
        match error {
            rustls::Error::InvalidCertificate(error) => match error {
                C::NotValidForName | C::NotValidForNameContext { .. } => Self::Name,
                C::Expired
                | C::ExpiredContext { .. }
                | C::NotValidYet
                | C::NotValidYetContext { .. } => Self::Date,
                // Another root of the same name, or a server without its key.
                C::UnknownIssuer | C::BadSignature => Self::Issuer,
                _ => Self::Tls,
            },
            rustls::Error::FailedToGetCurrentTime => Self::Time,
            _ => Self::Tls,
        }
    }
}

#[derive(Debug)]
struct Clock(fn() -> Option<u64>);
impl TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        (self.0)()
            .map(|seconds| UnixTime::since_unix_epoch(core::time::Duration::from_secs(seconds)))
    }
}

/// Which servers are trusted. There is no list of public authorities.
pub struct Client(Arc<ClientConfig>);
impl Client {
    /// `now` gives the seconds of UTC, none while they are not known.
    pub fn new(roots: &[&[u8]], now: fn() -> Option<u64>) -> Result<Self, Error> {
        let mut store = RootCertStore::empty();
        for root in roots {
            store
                .add(CertificateDer::from(root.to_vec()))
                .map_err(|_| Error::Root)?;
        }
        let mut config = ClientConfig::builder_with_details(
            Arc::new(provider::provider()),
            Arc::new(Clock(now)),
        )
        .with_protocol_versions(&[&TLS13])?
        .with_root_certificates(store)
        .with_no_client_auth();
        config.resumption = Resumption::disabled();
        Ok(Self(Arc::new(config)))
    }

    /// One connection that brings `bytes` bytes of the file from `from` on, or
    /// fewer at its end.
    pub fn part(&self, url: &str, from: u64, bytes: u64) -> Result<Part, Error> {
        let (host, path) = address(url).ok_or(Error::Address)?;
        let last = bytes
            .checked_sub(1)
            .and_then(|last| from.checked_add(last))
            .ok_or(Error::Address)?;
        let name = ServerName::try_from(host.to_string()).map_err(|_| Error::Address)?;
        let mut part = Part {
            connection: UnbufferedClientConnection::new(self.0.clone(), name)?,
            request: Some(
                format!(
                    "GET /{path} HTTP/1.1\r\nHost: {host}\r\nRange: bytes={from}-{last}\r\n\
                     Accept-Encoding: identity\r\nConnection: close\r\n\r\n"
                )
                .into_bytes(),
            ),
            incoming: vec![0; INCOMING],
            start: 0,
            end: 0,
            outgoing: Vec::new(),
            sent: 0,
            response: Response::new(from, bytes),
        };
        part.advance(&mut |_| ())?;
        Ok(part)
    }
}

/// One download. Send all of `outgoing` first, then receive into `room`, until
/// `is_done`. After an error the connection is of no use.
pub struct Part {
    connection: UnbufferedClientConnection,
    request: Option<Vec<u8>>,
    incoming: Vec<u8>,
    start: usize,
    end: usize,
    outgoing: Vec<u8>,
    sent: usize,
    response: Response,
}
impl Part {
    /// Before receiving another part, require the total size returned by
    /// the first one. A mismatch fails before any body bytes are delivered.
    pub fn expect_total(&mut self, total: u64) {
        self.response.expected = Some(total);
    }
    /// Before receiving the response, allow a server to cap this range. Its
    /// first byte must still match and its length must be at least `minimum`
    /// (at least one byte), unless the requested range itself is shorter.
    /// Continue with a new part at the number of bytes actually delivered.
    /// Without this call the server must return the entire requested range.
    pub fn allow_shorter_range(&mut self, minimum: u64) {
        self.response.minimum = minimum.max(1);
    }
    /// What must go to the server now, in this order.
    pub fn outgoing(&self) -> &[u8] {
        &self.outgoing[self.sent..]
    }
    pub fn sent(&mut self, bytes: usize) {
        assert!(bytes <= self.outgoing().len());
        self.sent += bytes;
        if self.sent == self.outgoing.len() {
            self.outgoing.clear();
            self.sent = 0;
        }
    }
    /// Where the next bytes from the server belong.
    pub fn room(&mut self) -> &mut [u8] {
        if self.start != 0 {
            self.incoming.copy_within(self.start..self.end, 0);
            self.end -= self.start;
            self.start = 0;
        }
        &mut self.incoming[self.end..]
    }
    /// `bytes` of `room` are filled. The file's bytes go to `body` in order.
    pub fn received(&mut self, bytes: usize, body: &mut dyn FnMut(&[u8])) -> Result<(), Error> {
        if bytes > self.incoming.len() - self.end {
            return Err(Error::Answer);
        }
        self.end += bytes;
        self.advance(body)
    }
    pub fn is_done(&self) -> bool {
        self.response.is_done()
    }
    /// The length of the whole file, once the server has said it.
    pub fn total(&self) -> Option<u64> {
        self.response.total()
    }

    fn advance(&mut self, body: &mut dyn FnMut(&[u8])) -> Result<(), Error> {
        while !self.is_done() {
            let UnbufferedStatus { discard, state } = self
                .connection
                .process_tls_records(&mut self.incoming[self.start..self.end]);
            let mut wait = false;
            match state? {
                ConnectionState::EncodeTlsData(mut data) => {
                    let at = self.outgoing.len();
                    let needed = match data.encode(&mut []) {
                        Err(EncodeError::InsufficientSize(size)) => size.required_size,
                        _ => return Err(Error::Tls),
                    };
                    self.outgoing.resize(at + needed, 0);
                    data.encode(&mut self.outgoing[at..])
                        .map_err(|_| Error::Tls)?;
                }
                // `outgoing` keeps the order, so the bytes count as sent.
                ConnectionState::TransmitTlsData(data) => data.done(),
                ConnectionState::ReadTraffic(mut data) => {
                    while let Some(record) = data.next_record() {
                        self.response.push(record?.payload, body)?;
                    }
                }
                ConnectionState::WriteTraffic(mut data) => match self.request.take() {
                    Some(request) => {
                        let at = self.outgoing.len();
                        let needed = match data.encrypt(&request, &mut []) {
                            Err(EncryptError::InsufficientSize(size)) => size.required_size,
                            _ => return Err(Error::Tls),
                        };
                        self.outgoing.resize(at + needed, 0);
                        data.encrypt(&request, &mut self.outgoing[at..])
                            .map_err(|_| Error::Tls)?;
                    }
                    None => wait = true,
                },
                ConnectionState::BlockedHandshake => wait = true,
                ConnectionState::PeerClosed | ConnectionState::Closed => return Err(Error::Ended),
                _ => return Err(Error::Tls),
            }
            self.start += discard;
            if wait {
                // A record that does not fit can never be finished.
                return if self.end - self.start < self.incoming.len() {
                    Ok(())
                } else {
                    Err(Error::Tls)
                };
            }
        }
        Ok(())
    }
}
