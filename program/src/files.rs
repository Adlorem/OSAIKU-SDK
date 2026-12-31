//! Open and save the files that the person chooses in the Files window.
//!
//! A program never names a path. It asks the system, the person chooses, and the
//! program gets a [`Scope`]: the right to that one file. Keep it with the document,
//! and [`Files::save`] writes there again. Nothing here waits, so the window's thread
//! does it: call [`Files::poll`] as often as [`Files::interval_us`] says.
use alloc::{boxed::Box, format, string::String, vec::Vec};
use osaiku_runtime::{
    launch::permission::{SELECTED_FILE_READ, SELECTED_FILE_WRITE},
    packages::status,
    picker::*,
};
use osaiku_ui::Identity;

/// How long a store that is in use is asked again.
const PATIENCE_MS: u64 = 10_000;
/// The last part of a file on a stick counts when the system has read all of it
/// back. That takes about as long as to write it.
const LAST_PART_MS: u64 = 30 * 60_000;
/// One turn of the window takes no longer than this.
const TURN_MS: u64 = 8;
const TURN_PARTS: usize = 256;
const MAX_PROPOSAL: usize = 64;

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
    /// The whole file.
    Opened {
        name: String,
        bytes: Vec<u8>,
        scope: Scope,
    },
    /// The scope is that of the file with this name, which may be another one than
    /// `save` got. An export is not the file of the document: release its scope, or the
    /// next save writes over what was exported.
    Saved { name: String, scope: Scope },
    /// The person closed the Files window.
    Cancelled,
    /// A file that was to be replaced is as it was, and its scope comes back.
    Failed(Trouble, Option<Scope>),
}
/// The right to one file, as long as the window is open. A program may have a few at a
/// time, so give back each one that no document needs: [`Files::release`].
#[must_use]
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
    /// Larger files are refused before they are read.
    most: u64,
    /// What a document without a name is called.
    unnamed: &'static str,
    window: Identity,
    request: Box<Request>,
    reply: Box<Reply>,
    sequence: u64,
    step: Step,
    saving: bool,
    /// The scope in use, and whether it came with `save`.
    scope: u64,
    given: bool,
    name: String,
    bytes: Vec<u8>,
    at: usize,
    busy_since: Option<u64>,
}
impl Files {
    /// Files have at most so many bytes: leave room in the memory of the package for what
    /// the program makes of one. `unnamed` is proposed for a document without a name, such
    /// as `"book.xlsx"`. Its ending is also the one for a name without any.
    pub fn new(most: u64, unnamed: &'static str) -> Self {
        Self {
            most,
            unnamed,
            window: osaiku_ui::input::Event::EMPTY.target,
            request: Box::new(Request::EMPTY),
            reply: Box::new(Reply::EMPTY),
            sequence: 0,
            step: Step::Idle,
            saving: false,
            scope: 0,
            given: false,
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
        (self.saving, self.given, self.step) = (false, false, Step::Ask);
    }
    /// Replace this file. Without one, and where it can only be read, the person chooses
    /// a place.
    pub fn save(&mut self, scope: Option<Scope>, name: &str, bytes: Vec<u8>) {
        let Some(scope) = scope else {
            return self.save_as(name, bytes);
        };
        (self.saving, self.given, self.scope) = (true, true, scope.0);
        (self.name, self.bytes) = (self.proposal(name), bytes);
        self.write();
    }
    /// Let the person choose a folder and a name. `name` is only proposed.
    pub fn save_as(&mut self, name: &str, bytes: Vec<u8>) {
        (self.saving, self.given, self.step) = (true, false, Step::Ask);
        (self.name, self.bytes) = (self.proposal(name), bytes);
    }
    /// No document needs this file any more.
    pub fn release(&mut self, scope: Scope) {
        if scope.0 != 0 {
            let present = core::mem::replace(&mut self.scope, scope.0);
            let _ = self.call(CANCEL, 0, 0);
            self.scope = present;
        }
    }
    /// A message to `WindowApplication::host_message`: Files opens a file with
    /// this program. `free` says whether it can take one now. Then the file
    /// comes from `poll` as if the person had chosen it here.
    pub fn host_message(&mut self, free: bool, message: &[u8], out: &mut [u8]) -> Option<usize> {
        let given = OpenScope::decode(message)?;
        let ours =
            (given.window, given.incarnation) == (self.window.window, self.window.incarnation);
        let accepted = free && ours && !self.is_busy();
        if accepted {
            (self.saving, self.given) = (false, false);
            (self.scope, self.step) = (given.token, Step::Name);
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
                    let last = self.step == Step::Write
                        && self.at != 0
                        && self.bytes.len() - self.at <= CAPACITY;
                    if now_ms - since > if last { LAST_PART_MS } else { PATIENCE_MS } {
                        return Some(self.fail(status::FAILED));
                    }
                    break;
                }
                // Only the person can say where else the document should go.
                Err(status::DENIED | status::STALE) if self.given => {
                    self.release(Scope(self.scope));
                    (self.given, self.step) = (false, Step::Ask);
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
        let scope = Scope(core::mem::take(&mut self.scope));
        let back = if self.given {
            Some(scope)
        } else {
            self.release(scope);
            None
        };
        let trouble = match code {
            status::STALE if choosing => return Done::Cancelled,
            status::DENIED => Trouble::Denied,
            status::STALE => Trouble::Changed,
            NO_SPACE => Trouble::NoSpace,
            TOO_LARGE => Trouble::TooLarge,
            NO_MEMORY => Trouble::NoMemory,
            _ => Trouble::Failed,
        };
        Done::Failed(trouble, back)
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
                self.bytes = buffer(size, self.most)?;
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
                        scope: Scope(core::mem::take(&mut self.scope)),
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
                        scope: Scope(core::mem::take(&mut self.scope)),
                    }));
                }
            }
        }
        Ok(None)
    }
    /// A name that Files accepts as a proposal: at most 64 bytes, without the signs that
    /// a name cannot have, and with an ending.
    fn proposal(&self, name: &str) -> String {
        let (unnamed, ending) = self.unnamed.rsplit_once('.').unwrap_or((self.unnamed, ""));
        let (stem, end) = name.rsplit_once('.').unwrap_or((name, ending));
        let barred = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
        let clean: String = stem
            .chars()
            .map(|c| if barred(c) { '-' } else { c })
            .collect();
        let clean = clean.trim_matches([' ', '.']);
        // A long ending is no ending but a part of the name, and is cut.
        let end = &end[..end.floor_char_boundary(8)];
        let stem = &clean[..clean.floor_char_boundary(MAX_PROPOSAL - 1 - end.len())];
        let stem = if stem.is_empty() { unnamed } else { stem };
        format!("{stem}.{end}")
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

fn buffer(size: u64, most: u64) -> Result<Vec<u8>, u64> {
    if size > most {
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
    fn a_large_file_is_refused_before_there_is_memory_for_it() {
        for size in [65, u64::MAX] {
            assert_eq!(buffer(size, 64), Err(TOO_LARGE));
        }
        let small = buffer(17, 64).unwrap();
        assert!(small.is_empty() && small.capacity() >= 17);
    }
    #[test]
    fn a_proposed_name_is_one_that_files_accepts() {
        let files = Files::new(64, "book.xlsx");
        assert_eq!(files.proposal("Budżet 2026.xlsx"), "Budżet 2026.xlsx");
        assert_eq!(files.proposal("a/b: c?.csv"), "a-b- c-.csv");
        assert_eq!(files.proposal(" ..xlsx"), "book.xlsx");
        assert_eq!(files.proposal(""), "book.xlsx");
        for name in [
            "ż".repeat(90) + ".xlsx",
            "a".repeat(90) + ".html",
            "a.".to_owned() + &"b".repeat(90),
            "x".into(),
        ] {
            let name = files.proposal(&name);
            assert!(
                name.len() <= MAX_PROPOSAL && valid_name(name.as_bytes()),
                "{name}"
            );
        }
    }
}
