//! What a question is about, from a closed list. A small model on the processor
//! picks a number and nothing else, so it cannot say anything about the system.
use super::{facts::Fact, op, Packet, SendError, Status, TextBuffer, BYTES, PAYLOAD};

/// The file of the model that the subjects were taught to is this long. The
/// window goes by it before anything is loaded. The model program compares the
/// digest of the whole file and does not pick subjects with another one.
pub const MODEL_BYTES: u64 = 639_446_688;
/// The longest question that is sorted, in bytes. A longer text is not a short
/// question about the system.
pub const QUESTION: usize = 384;
pub const COUNT: usize = 4;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    /// Not the system, or not clearly. The main model answers.
    Other = 0,
    Resources = 1,
    Programs = 2,
    Errors = 3,
}
impl Subject {
    pub const fn decode(number: u64) -> Option<Self> {
        match number {
            0 => Some(Self::Other),
            1 => Some(Self::Resources),
            2 => Some(Self::Programs),
            3 => Some(Self::Errors),
            _ => None,
        }
    }
    /// What the system itself answers then.
    pub const fn fact(self) -> Option<Fact> {
        match self {
            Self::Other => None,
            Self::Resources => Some(Fact::Resources),
            Self::Programs => Some(Fact::Programs),
            Self::Errors => Some(Fact::Errors),
        }
    }
}

/// A little more than the service takes to give up, so that it can say why.
const ANSWER_MS: u64 = 6000;

/// One question on its way to the small model, from the window's side.
pub struct Question {
    text: TextBuffer<QUESTION>,
    request: u64,
    window: u64,
    incarnation: u64,
    offset: usize,
    /// The part at the offset has gone and was not answered yet.
    sent: bool,
    until: Option<u64>,
}
impl Question {
    pub const EMPTY: Self = Self {
        text: TextBuffer::EMPTY,
        request: 0,
        window: 0,
        incarnation: 0,
        offset: 0,
        sent: false,
        until: None,
    };
    pub fn active(&self) -> bool {
        self.until.is_some()
    }
    /// Whether this is a question that the small model takes.
    pub fn fits(text: &str) -> bool {
        (1..=QUESTION).contains(&text.len()) && !text.contains('\0')
    }
    /// The one before is given up. `tick` sends this one.
    pub fn begin(
        &mut self,
        text: &str,
        window: u64,
        incarnation: u64,
        now: u64,
    ) -> Result<(), Status> {
        self.end();
        if !Self::fits(text) {
            return Err(Status::Invalid);
        }
        self.request = self.request.checked_add(1).ok_or(Status::Limit)?;
        self.text.append(text)?;
        (self.window, self.incarnation) = (window, incarnation);
        self.until = Some(now.saturating_add(ANSWER_MS));
        Ok(())
    }
    pub fn end(&mut self) {
        self.text.clear();
        self.offset = 0;
        self.sent = false;
        self.until = None;
    }
    fn part(&self) -> &[u8] {
        let left = &self.text.as_str().as_bytes()[self.offset..];
        &left[..left.len().min(PAYLOAD)]
    }
    fn packet(&self) -> Packet {
        Packet {
            operation: op::SUBJECT,
            session: 1,
            request: self.request,
            window: self.window,
            incarnation: self.incarnation,
            offset: self.offset as u64,
            value: self.text.as_str().len() as u64,
        }
    }
    /// Send what is to be sent. The question is over when this says how.
    pub fn tick(
        &mut self,
        now: u64,
        mut send: impl FnMut(&[u8]) -> Result<(), SendError>,
    ) -> Option<Result<Subject, Status>> {
        if now >= self.until? {
            self.end();
            return Some(Err(Status::RequestTimeout));
        }
        if self.sent {
            return None;
        }
        let mut bytes = [0; BYTES];
        let sent = self
            .packet()
            .encode(self.part(), &mut bytes)
            .map_or(Err(SendError::Unavailable), |n| send(&bytes[..n]));
        for b in &mut bytes {
            unsafe { core::ptr::write_volatile(b, 0) }
        }
        match sent {
            Ok(()) => self.sent = true,
            Err(SendError::Full) => {}
            Err(SendError::Unavailable) => {
                self.end();
                return Some(Err(Status::Unavailable));
            }
        }
        None
    }
    /// A message of the service. The question is over when this says how.
    pub fn receive(&mut self, bytes: &[u8]) -> Option<Result<Subject, Status>> {
        let (packet, payload) = Packet::decode(bytes)?;
        if !self.sent || !packet.response_to(self.packet()) {
            return None;
        }
        let end = self.offset + self.part().len();
        let last = end == self.text.as_str().len();
        let result = match packet.status() {
            Some(Status::Ok) if !last => {
                self.offset = end;
                self.sent = false;
                return None;
            }
            Some(Status::Complete) if last => payload
                .try_into()
                .ok()
                .and_then(|n| Subject::decode(u64::from_le_bytes(n)))
                .ok_or(Status::Invalid),
            Some(Status::Ok | Status::Complete) | None => Err(Status::Invalid),
            Some(status) => Err(status),
        };
        self.end();
        Some(result)
    }
}
