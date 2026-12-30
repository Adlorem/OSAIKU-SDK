//! Open and save the files that the person chooses in the Files window.
//!
//! An application never names a path. It asks the system, the person chooses,
//! and the application gets a scope: the right to that one file. Nothing here
//! waits, so the window thread can do it: call [`Files::poll`] as often as
//! [`Files::interval_us`] says.
use alloc::{boxed::Box, string::String, vec::Vec};
use osaiku_runtime::{
    launch::permission::{SELECTED_FILE_READ, SELECTED_FILE_WRITE},
    packages::status,
    picker::*,
};
use osaiku_ui::Identity;

/// Leave most of Paint's 256 MiB budget for both drawings, history,
/// worker buffers, private copies and the window. Check before reading.
const MAX_BYTES: u64 = 64 << 20;
/// How long a store that is in use is asked again.
const PATIENCE_MS: u64 = 10_000;
/// One turn of the window takes no longer than this.
const TURN_MS: u64 = 8;
const TURN_PARTS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The package has no permission for it.
    Denied,
    /// Somebody else has changed the file, or it is gone.
    Changed,
    NoSpace,
    TooLarge,
    NoMemory,
    Failed,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Done {
    /// The whole file. Give the scope to [`Files::adopt`] when it is what you
    /// expected and to [`Files::release`] when it is not.
    Opened {
        name: String,
        bytes: Vec<u8>,
        scope: Scope,
    },
    /// Give the scope to [`Files::adopt`], and [`Files::save`] writes to this file
    /// from now on. An export is not the file of the document: give the scope to
    /// [`Files::release`], or the next save writes over what was exported.
    Saved { name: String, scope: Scope },
    /// The person closed the Files window.
    Cancelled,
    /// A file that was to be replaced is as it was.
    Failed(Trouble),
}
/// The right to one file, as long as the window is open.
#[derive(Debug, PartialEq, Eq)]
pub struct Scope(u64);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Idle,
    Ask,
    Choice,
    Name,
    Size,
    Read(usize),
    Begin,
    Write,
}
pub struct Files {
    window: Identity,
    request: Box<Request>,
    reply: Box<Reply>,
    sequence: u64,
    step: Step,
    saving: bool,
    /// The scope in use, and the one of the file that belongs to the document.
    scope: u64,
    home: u64,
    name: String,
    bytes: Vec<u8>,
    at: usize,
    busy_since: Option<u64>,
}
impl Files {
    pub fn new() -> Self {
        Self {
            window: osaiku_ui::input::Event::EMPTY.target,
            request: Box::new(Request::EMPTY),
            reply: Box::new(Reply::EMPTY),
            sequence: 0,
            step: Step::Idle,
            saving: false,
            scope: 0,
            home: 0,
            name: String::new(),
            bytes: Vec::new(),
            at: 0,
            busy_since: None,
        }
    }
    /// Pass on every `submitted`: a scope belongs to a window.
    pub fn window(&mut self, window: Identity) {
        self.window = window;
    }
    pub fn is_busy(&self) -> bool {
        self.step != Step::Idle
    }
    /// Nothing wakes the window when the person has chosen, so it has to ask.
    pub fn interval_us(&self) -> Option<u64> {
        match self.step {
            Step::Idle => None,
            Step::Ask | Step::Choice => Some(80_000),
            _ => Some(1_000),
        }
    }
    /// Let the person choose a file.
    pub fn open(&mut self) {
        (self.saving, self.step) = (false, Step::Ask);
    }
    /// Replace the file that belongs to the document. Without one, or where the
    /// file can only be read, the person chooses a place.
    pub fn save(&mut self, name: &str, bytes: Vec<u8>) {
        if self.home == 0 {
            return self.save_as(name, bytes);
        }
        (self.saving, self.scope) = (true, self.home);
        (self.name, self.bytes) = (name.into(), bytes);
        self.write();
    }
    /// Let the person choose a folder and a name. `name` is only proposed.
    pub fn save_as(&mut self, name: &str, bytes: Vec<u8>) {
        (self.saving, self.step) = (true, Step::Ask);
        (self.name, self.bytes) = (name.into(), bytes);
    }
    /// The file belongs to the document from now on, and `save` replaces it.
    pub fn adopt(&mut self, scope: Scope) {
        let old = core::mem::replace(&mut self.home, scope.0);
        if old != self.home {
            self.release(Scope(old));
        }
    }
    /// The document belongs to no file.
    pub fn leave(&mut self) {
        self.adopt(Scope(0));
    }
    pub fn release(&mut self, scope: Scope) {
        if scope.0 != 0 {
            self.scope = scope.0;
            let _ = self.call(CANCEL, 0, 0);
        }
    }
    /// A message to `WindowApplication::host_message`: Files opens a file with
    /// this application. `free` says whether it can take one now. Then the file
    /// comes from `poll` as if the person had chosen it here.
    pub fn host_message(&mut self, free: bool, message: &[u8], out: &mut [u8]) -> Option<usize> {
        let given = OpenScope::decode(message)?;
        let ours =
            (given.window, given.incarnation) == (self.window.window, self.window.incarnation);
        let accepted = free && ours && !self.is_busy();
        if accepted {
            (self.saving, self.scope, self.step) = (false, given.token, Step::Name);
        }
        let answer = given.reply(accepted);
        out.get_mut(..answer.len())?.copy_from_slice(&answer);
        Some(answer.len())
    }

    /// Go on, and say when it is done.
    pub fn poll(&mut self, now_ms: u64) -> Option<Done> {
        for _ in 0..TURN_PARTS {
            if self.step == Step::Idle {
                break;
            }
            match self.advance() {
                Ok(None) => self.busy_since = None,
                Ok(done) => {
                    (self.step, self.busy_since) = (Step::Idle, None);
                    return done;
                }
                // The person may take as long as they like.
                Err(status::BUSY) if self.step == Step::Choice => break,
                // To repeat a part is safe: it is written once, or the whole
                // replacement is abandoned and the old file stays.
                Err(status::BUSY) => {
                    let since = *self.busy_since.get_or_insert(now_ms);
                    if now_ms - since > PATIENCE_MS {
                        return Some(self.fail(status::FAILED));
                    }
                    break;
                }
                // Only the person can say where else the document should go.
                Err(status::DENIED | status::STALE)
                    if self.saving && self.scope == self.home && self.home != 0 =>
                {
                    self.leave();
                    self.step = Step::Ask;
                }
                Err(code) => return Some(self.fail(code)),
            }
            if osaiku_runtime::monotonic_ms().unwrap_or(0) > now_ms + TURN_MS {
                break;
            }
        }
        None
    }
    fn fail(&mut self, code: u64) -> Done {
        let choosing = matches!(self.step, Step::Ask | Step::Choice);
        (self.step, self.busy_since) = (Step::Idle, None);
        self.bytes = Vec::new();
        if self.scope != self.home {
            self.release(Scope(self.scope));
        }
        match code {
            status::STALE if choosing => Done::Cancelled,
            status::DENIED => Done::Failed(Trouble::Denied),
            status::STALE => Done::Failed(Trouble::Changed),
            NO_SPACE => Done::Failed(Trouble::NoSpace),
            TOO_LARGE => Done::Failed(Trouble::TooLarge),
            NO_MEMORY => Done::Failed(Trouble::NoMemory),
            _ => Done::Failed(Trouble::Failed),
        }
    }
    fn advance(&mut self) -> Result<Option<Done>, u64> {
        match self.step {
            Step::Idle => {}
            Step::Ask => {
                self.scope = 0;
                let asked = if self.saving {
                    let name = core::mem::take(&mut self.name);
                    self.request.bytes[..name.len()].copy_from_slice(name.as_bytes());
                    let asked = self.call(CREATE, 0, name.len());
                    self.name = name;
                    asked
                } else {
                    self.call(OPEN, 0, 0)
                };
                // BUSY with a token: the Files window is open. Without one the
                // system could not open it now.
                self.scope = self.reply.token;
                if self.scope == 0 {
                    return asked.and(Err(status::FAILED));
                }
                self.step = Step::Choice;
                return asked.map(|()| None);
            }
            Step::Choice => {
                self.call(STATUS, 0, 0)?;
                self.step = Step::Name;
            }
            Step::Name => {
                self.call(NAME, 0, 0)?;
                self.name = String::from_utf8_lossy(self.answer()).into_owned();
                if self.saving {
                    self.write();
                } else {
                    self.step = Step::Size;
                }
            }
            Step::Size => {
                self.call(SIZE, 0, 0)?;
                let size = self.answer().try_into().map_or(0, u64::from_le_bytes);
                self.bytes = file_buffer(size)?;
                self.step = Step::Read(size as usize);
            }
            Step::Read(size) => {
                let part = CAPACITY.min(size - self.bytes.len());
                if part != 0 {
                    self.call(READ, self.bytes.len(), part)?;
                    if self.reply.length != part as u64 {
                        return Err(status::STALE);
                    }
                    self.bytes.extend_from_slice(&self.reply.bytes[..part]);
                }
                if self.bytes.len() == size {
                    return Ok(Some(Done::Opened {
                        name: self.name.clone(),
                        bytes: core::mem::take(&mut self.bytes),
                        scope: Scope(self.scope),
                    }));
                }
            }
            Step::Begin => {
                self.call(BEGIN_REPLACE, self.bytes.len(), 0)?;
                self.step = Step::Write;
            }
            Step::Write => {
                let part = CAPACITY.min(self.bytes.len() - self.at);
                self.request.bytes[..part].copy_from_slice(&self.bytes[self.at..][..part]);
                let whole = self.bytes.len() <= CAPACITY;
                self.call(if whole { REPLACE } else { WRITE }, self.at, part)?;
                self.at += part;
                if self.at == self.bytes.len() {
                    self.bytes = Vec::new();
                    return Ok(Some(Done::Saved {
                        name: self.name.clone(),
                        scope: Scope(self.scope),
                    }));
                }
            }
        }
        Ok(None)
    }
    /// The person sees the old file until the last part is there, so whatever
    /// happens on the way, no half file is left.
    fn write(&mut self) {
        self.at = 0;
        self.step = if self.bytes.len() <= CAPACITY {
            Step::Write
        } else {
            Step::Begin
        };
    }
    fn answer(&self) -> &[u8] {
        &self.reply.bytes[..self.reply.length as usize]
    }
    /// One call. `length` bytes of the request are already in place for the
    /// operations that send some; every other byte has to be zero.
    fn call(&mut self, operation: u64, offset: usize, length: usize) -> Result<(), u64> {
        self.sequence += 1;
        let r = &mut *self.request;
        (r.sequence, r.operation, r.token) = (self.sequence, operation, self.scope);
        (r.window, r.incarnation) = (self.window.window, self.window.incarnation);
        (r.offset, r.length) = (offset as u64, length as u64);
        r.rights = match operation {
            OPEN => SELECTED_FILE_READ | SELECTED_FILE_WRITE,
            CREATE => SELECTED_FILE_WRITE,
            _ => 0,
        };
        let result = exchange_into(r, &mut self.reply);
        if matches!(operation, CREATE | REPLACE | WRITE) {
            r.bytes[..length].fill(0);
        }
        match (result, self.reply.status) {
            (Err(_), _) => Err(status::FAILED),
            (Ok(()), status::OK) => Ok(()),
            (Ok(()), code) => Err(code),
        }
    }
}
/// Not one of the system's numbers.
const TOO_LARGE: u64 = u64::MAX;
const NO_MEMORY: u64 = u64::MAX - 1;

fn file_buffer(size: u64) -> Result<Vec<u8>, u64> {
    if size > MAX_BYTES {
        return Err(TOO_LARGE);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(|_| NO_MEMORY)?;
    // Fill only the blocks that arrive, without zeroing the whole file first.
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_large_sizes_before_allocating() {
        for size in [MAX_BYTES + 1, 256 << 20, u64::MAX] {
            assert_eq!(file_buffer(size), Err(TOO_LARGE));
        }
        let small = file_buffer(17).unwrap();
        assert!(small.is_empty() && small.capacity() >= 17);
    }
}
