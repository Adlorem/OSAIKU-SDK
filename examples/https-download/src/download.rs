//! The network service carries the bytes of `osaiku_https`. Every connection is
//! one part of the file, within the budget of one permission.
use osaiku_https::{address, Client, Error, Part};
use osaiku_runtime::network::{
    self as net,
    control::{self, DataClass, Destination, Redaction},
    error, kind, op, Message,
};
use sha2::{Digest, Sha256};

const PORT: u16 = 443;
/// Certificates and record headers come on top, below the 8 MiB of a permission.
const PART: u64 = 4 * 1024 * 1024;

static mut WIRE: [u8; net::BULK] = [0; net::BULK];
fn wire() -> &'static mut [u8] {
    // SAFETY: one thread, and no caller keeps the slice over another call.
    unsafe { &mut *core::ptr::addr_of_mut!(WIRE) }
}

#[derive(Clone, Copy, Debug)]
pub enum Failure {
    /// The network service's own number.
    Network(i64),
    Https(Error),
}
impl From<i64> for Failure {
    fn from(code: i64) -> Self {
        Self::Network(code)
    }
}
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Https(error)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Ask,
    Consent,
    Resolve,
    Open,
    Send,
    Receive,
    Close,
}

pub struct Download {
    client: Client,
    url: &'static str,
    server: Option<[u8; 4]>,
    step: Step,
    consent: u64,
    handle: u64,
    /// A submitted request whose answer was not taken yet.
    receipt: u64,
    deadline: u64,
    part: Option<Part>,
    hash: Sha256,
    pub received: u64,
    pub total: u64,
}
impl Download {
    pub fn new(root: &[u8], url: &'static str) -> Result<Self, Failure> {
        let now = || Some(osaiku_runtime::wall_clock::utc_micros()? as u64 / 1_000_000);
        Ok(Self {
            client: Client::new(&[root], now)?,
            url,
            server: None,
            step: Step::Ask,
            consent: 0,
            handle: 0,
            receipt: 0,
            deadline: 0,
            part: None,
            hash: Sha256::new(),
            received: 0,
            total: 0,
        })
    }
    pub fn waits_for_consent(&self) -> bool {
        self.step == Step::Consent
    }
    pub fn digest(&self) -> [u8; 32] {
        self.hash.clone().finalize().into()
    }

    /// One step. True when the whole file is here, `None` when there is nothing
    /// to do yet.
    pub fn advance(&mut self, now: u64) -> Result<Option<bool>, Failure> {
        match self.step {
            Step::Ask => {
                let (host, _) = address(self.url).ok_or(Error::Address)?;
                let destination = match self.server {
                    Some(server) => Destination::Tcp(server, PORT),
                    None => Destination::Dns(host),
                };
                self.deadline = now + 60_000;
                let mut intent = control::outbound(
                    destination,
                    "HTTPS download",
                    DataClass::Metadata,
                    Redaction::NotNeeded,
                    self.deadline,
                    1,
                )?;
                control::for_site(&mut intent, host, PORT, true)?;
                if intent.kind == kind::TCP {
                    intent.budget = control::SITE_TRANSFER_BYTES;
                }
                self.consent = match net::exchange(&intent) {
                    Err(error::BUSY) => return Ok(None),
                    receipt => receipt?.id,
                };
                self.step = Step::Consent;
            }
            Step::Consent => {
                let mut query = Message::new(op::OUTBOUND_RESULT);
                query.id = self.consent;
                let reply = match net::exchange(&query) {
                    Err(error::BUSY) => return Ok(None),
                    reply => reply?,
                };
                if reply.result != 0 || reply.handle == 0 {
                    return Err(error::DENIED.into());
                }
                self.handle = reply.handle;
                self.step = match self.server {
                    Some(_) => Step::Open,
                    None => Step::Resolve,
                };
            }
            Step::Resolve => {
                let Some(reply) = self.exchange(Message::new(op::RESOLVE))? else {
                    return Ok(None);
                };
                let server = reply.payload()?.try_into().map_err(|_| error::INVALID)?;
                self.server = Some(server);
                self.step = Step::Close;
            }
            Step::Open => {
                if self.exchange(Message::new(op::OPEN))?.is_none() {
                    return Ok(None);
                }
                self.part = Some(self.client.part(self.url, self.received, PART)?);
                self.step = Step::Send;
            }
            Step::Send => {
                let part = self.part.as_mut().ok_or(error::INVALID)?;
                let bytes = part.outgoing();
                let count = bytes.len().min(net::BULK);
                if count == 0 {
                    self.step = Step::Receive;
                    return Ok(Some(false));
                }
                wire()[..count].copy_from_slice(&bytes[..count]);
                let mut request = Message::new(op::SEND);
                request.length = count as u64;
                let Some(reply) = self.exchange(request)? else {
                    return Ok(None);
                };
                // Accepted bytes, perhaps only the first of them.
                if let Some(part) = &mut self.part {
                    part.sent(count.min(reply.flags as usize));
                }
            }
            Step::Receive => {
                let part = self.part.as_mut().ok_or(error::INVALID)?;
                let mut request = Message::new(op::RECEIVE);
                request.length = part.room().len().min(net::BULK) as u64;
                let reply = match self.exchange(request) {
                    Err(error::CLOSED) => return Err(Error::Ended.into()),
                    reply => reply?,
                };
                let Some(reply) = reply else {
                    return Ok(None);
                };
                let count = reply.length as usize;
                let part = self.part.as_mut().ok_or(error::INVALID)?;
                part.room()[..count].copy_from_slice(&wire()[..count]);
                let (hash, received) = (&mut self.hash, &mut self.received);
                part.received(count, &mut |body| {
                    hash.update(body);
                    *received += body.len() as u64;
                })?;
                if let Some(total) = part.total() {
                    if self.total != 0 && self.total != total {
                        // Another file stands at the address now.
                        return Err(Error::Answer.into());
                    }
                    self.total = total;
                }
                self.step = if part.is_done() {
                    self.part = None;
                    Step::Close
                } else {
                    Step::Send
                };
            }
            Step::Close => {
                if self.exchange(Message::new(op::CLOSE))?.is_none() {
                    return Ok(None);
                }
                self.handle = 0;
                self.step = Step::Ask;
                return Ok(Some(self.total != 0 && self.received == self.total));
            }
        }
        Ok(Some(false))
    }

    /// Submits once and then asks for the answer.
    fn exchange(&mut self, mut request: Message) -> Result<Option<Message>, i64> {
        if self.receipt == 0 {
            request.handle = self.handle;
            request.deadline = self.deadline;
            self.receipt = match net::exchange_bulk(&request, wire()) {
                // Nothing was accepted yet.
                Err(error::BUSY) => return Ok(None),
                receipt => receipt?.id,
            };
        }
        let mut poll = Message::new(op::POLL);
        poll.id = self.receipt;
        let reply = net::exchange_bulk(&poll, wire());
        if matches!(reply, Err(error::BUSY)) {
            return Ok(None);
        }
        self.receipt = 0;
        let reply = reply?;
        match reply.result {
            0 => Ok(Some(reply)),
            code => Err(code),
        }
    }
}
impl Drop for Download {
    /// CANCEL ends the connection and its permission at once. It names a request,
    /// and one that nobody asks about would keep the next download waiting.
    fn drop(&mut self) {
        if self.receipt == 0 && self.handle != 0 {
            let mut close = Message::new(op::CLOSE);
            close.handle = self.handle;
            self.receipt = net::exchange(&close).map_or(0, |receipt| receipt.id);
        }
        if self.receipt != 0 {
            let mut cancel = Message::new(op::CANCEL);
            cancel.id = self.receipt;
            let _ = net::exchange(&cancel);
        }
    }
}
