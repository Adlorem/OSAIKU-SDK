//! What a question is about, from a closed list. A small model on the processor
//! picks a number and nothing else, so it cannot say anything about the system.
//! Another small model answers in the words of `commands`. A question goes to
//! whichever of them is there, and comes back the same way.
use super::{
    commands::{Wanted, ANSWER},
    op, Packet, SendError, Status, TextBuffer, BYTES, PAYLOAD,
};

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
}

/// The window waits this much longer than the service takes to give up, so that
/// the service can say why.
const LATER_MS: u64 = 1000;

/// One question on its way to the small model, from the window's side.
pub struct Question {
    text: TextBuffer<QUESTION>,
    wanted: Wanted,
    request: u64,
    window: u64,
    incarnation: u64,
    offset: usize,
    /// The part at the offset has gone and was not answered yet.
    sent: bool,
    until: Option<u64>,
    /// What has come of the answer, and how long all of it is once that is known.
    answer: [u8; ANSWER],
    got: usize,
    whole: Option<usize>,
}
impl Question {
    pub const EMPTY: Self = Self {
        text: TextBuffer::EMPTY,
        wanted: Wanted::Command,
        request: 0,
        window: 0,
        incarnation: 0,
        offset: 0,
        sent: false,
        until: None,
        answer: [0; ANSWER],
        got: 0,
        whole: None,
    };
    /// What was asked for, last or now.
    pub fn wanted(&self) -> Wanted {
        self.wanted
    }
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
        wanted: Wanted,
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
        self.wanted = wanted;
        (self.window, self.incarnation) = (window, incarnation);
        self.until = Some(now.saturating_add(wanted.limit_ms() + LATER_MS));
        Ok(())
    }
    /// The question is over, or given up. Its answer goes too.
    pub fn end(&mut self) {
        self.text.clear();
        for b in &mut self.answer {
            unsafe { core::ptr::write_volatile(b, 0) }
        }
        self.got = 0;
        self.stop();
    }
    fn stop(&mut self) {
        self.offset = 0;
        self.sent = false;
        self.until = None;
        self.whole = None;
    }
    /// The answer to the question that has ended well, until `end` or the next.
    pub fn answer(&self) -> &str {
        core::str::from_utf8(&self.answer[..self.got]).unwrap_or("")
    }
    fn part(&self) -> &[u8] {
        if self.whole.is_some() {
            return &[];
        }
        let left = &self.text.as_str().as_bytes()[self.offset..];
        &left[..left.len().min(PAYLOAD)]
    }
    fn packet(&self) -> Packet {
        Packet {
            operation: op::SUBJECT,
            session: self.wanted as u64,
            request: self.request,
            window: self.window,
            incarnation: self.incarnation,
            offset: self.whole.map_or(self.offset, |_| self.got) as u64,
            value: self.whole.unwrap_or(self.text.as_str().len()) as u64,
        }
    }
    /// Send what is to be sent. The question is over when this says how.
    pub fn tick(
        &mut self,
        now: u64,
        mut send: impl FnMut(&[u8]) -> Result<(), SendError>,
    ) -> Option<Result<(), Status>> {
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
    pub fn receive(&mut self, bytes: &[u8]) -> Option<Result<(), Status>> {
        let (packet, payload) = Packet::decode(bytes)?;
        if !self.sent || !packet.response_to(self.packet()) {
            return None;
        }
        let end = self.offset + self.part().len();
        let last = end == self.text.as_str().len();
        let result = match packet.status() {
            Some(Status::Ok) if self.whole.is_none() && !last => {
                self.offset = end;
                self.sent = false;
                return None;
            }
            Some(Status::Complete) if self.whole.is_some() || last => {
                match self.more(packet.length(), payload) {
                    Ok(false) => {
                        self.sent = false;
                        return None;
                    }
                    more => more.map(|_| ()),
                }
            }
            Some(Status::Ok | Status::Complete) | None => Err(Status::Invalid),
            Some(status) => Err(status),
        };
        match result {
            Ok(()) => self.stop(),
            Err(_) => self.end(),
        }
        Some(result)
    }
    /// The next bytes of an answer of this length. True: that is all of it.
    fn more(&mut self, whole: usize, bytes: &[u8]) -> Result<bool, Status> {
        let end = self.got + bytes.len();
        if bytes.is_empty()
            || end > whole
            || whole > ANSWER
            || self.whole.is_some_and(|w| w != whole)
        {
            return Err(Status::Invalid);
        }
        self.answer[self.got..end].copy_from_slice(bytes);
        (self.got, self.whole) = (end, Some(whole));
        if end < whole {
            return Ok(false);
        }
        core::str::from_utf8(&self.answer[..end])
            .map(|_| true)
            .map_err(|_| Status::Invalid)
    }
}
