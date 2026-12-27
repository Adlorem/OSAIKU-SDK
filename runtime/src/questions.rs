//! Questions of an agent to a window. The application answers with text from its
//! own data, so that an agent never has to read a picture: not the pixels of a
//! schematic, nor the few rows of a list that fit on the screen.
//!
//! An application takes part with `permission::AGENT_ANSWERS`, which the person
//! sees when it is installed, and with `hosted::WindowApplication::answer`. An
//! answer only reads. The system brings a question only from the Assistant, and
//! only to a window that the person has shared: with the agent of Remote work, or
//! with the conversation of the Assistant by a press on its button. That lasts
//! until the person ends it, covers the desktop or asks nothing for a while.
//!
//! A question is one line of text, a command of the application and its words.
//! Two of them mean the same everywhere: `help` lists what may be asked, and
//! `about` followed by what a person wrote gives the facts that belong to it.
//!
//! Putting text into the window is a right and a call of its own, see `Change`.
use core::fmt;

mod change;
pub use change::{Act, Change, Outcome, CHANGE_BYTES};

pub const SYSCALL: u64 = 434;
pub const QUESTION_BYTES: usize = 512;
/// The most text that one answer brings. The next part is another question with
/// the same text and a larger offset.
pub const PAGE: usize = 4096;
/// How long a window may think. An application answers from tables in memory.
pub const PATIENCE_MS: u64 = 5_000;
/// How long a window stays connected with the conversation without a question.
pub const CONNECTED_MS: u64 = 15 * 60_000;

/// Whom the person has let ask.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub enum Via {
    /// The conversation of the Assistant, about the window connected with it.
    Conversation = 1,
    /// The agent of Remote work, about the window shared with it.
    RemoteWork = 2,
}
impl Via {
    pub fn from_wire(value: u64) -> Option<Self> {
        [Self::Conversation, Self::RemoteWork]
            .into_iter()
            .find(|via| *via as u64 == value)
    }
}
/// What the system is asked for. All but NEXT and REPLY belong to the Assistant.
pub mod op {
    /// The window number rsi, from the top one, that answers questions.
    pub const WINDOW: u64 = 1;
    /// Connect a window with the conversation. Needs a fresh press on the control
    /// whose action is `window-connect`.
    pub const CONNECT: u64 = 2;
    pub const DISCONNECT: u64 = 3;
    /// Ask by way of rsi. The result is a ticket.
    pub const ASK: u64 = 4;
    /// The answer for ticket rsi, once. BUSY: it is not there yet.
    pub const TAKE: u64 = 5;
    pub const CANCEL: u64 = 6;
    /// The application takes the question that waits for one of its windows.
    pub const NEXT: u64 = 7;
    /// The application answers question rsi.
    pub const REPLY: u64 = 8;
    /// The milliseconds that the connected window has left without a question.
    /// TIMEOUT, once: its time has passed. PERMISSION_DENIED: there is none.
    pub const LEFT: u64 = 9;
    /// 1: the application of the connected window takes changes. 0: it does not.
    pub const CHANGES: u64 = 10;
    /// Change the connected window's data as `Change` says. Needs a fresh press on
    /// the control `window-change`, or for rsi = 2, to undo, on `window-undo`. The
    /// result is a ticket for TAKE. There `revision` of the answer is an `Outcome`,
    /// and TIMEOUT means for certain that nothing has changed.
    pub const CHANGE: u64 = 11;
    /// The application takes the change that waits for one of its windows, after
    /// NEXT has given 1. It answers with REPLY.
    pub const NEXT_CHANGE: u64 = 12;
}

/// A question on its way. Who asks says only the text and the offset.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Question {
    pub id: u64,
    pub window: u64,
    pub incarnation: u64,
    pub offset: u32,
    pub length: u32,
    pub text: [u8; QUESTION_BYTES],
}
impl Question {
    pub const EMPTY: Self = Self {
        id: 0,
        window: 0,
        incarnation: 0,
        offset: 0,
        length: 0,
        text: [0; QUESTION_BYTES],
    };
    /// One line of text without spaces around it.
    pub fn new(text: &str, offset: u32) -> Option<Self> {
        let mut question = Self {
            offset,
            length: text.len() as u32,
            ..Self::EMPTY
        };
        question
            .text
            .get_mut(..text.len())?
            .copy_from_slice(text.as_bytes());
        question.text().map(|_| question)
    }
    pub fn text(&self) -> Option<&str> {
        let text = core::str::from_utf8(self.text.get(..self.length as usize)?).ok()?;
        (!text.is_empty() && text.trim() == text && !text.chars().any(char::is_control))
            .then_some(text)
    }
}
/// A part of an answer.
#[repr(C)]
pub struct Answer {
    /// Another number means that the data has changed: parts of answers with
    /// different numbers do not fit together.
    pub revision: u64,
    /// The length of the whole answer in bytes.
    pub total: u32,
    pub length: u32,
    pub text: [u8; PAGE],
}
impl Answer {
    pub const EMPTY: Self = Self {
        revision: 0,
        total: 0,
        length: 0,
        text: [0; PAGE],
    };
    /// Whether this is what comes after so many bytes of an answer.
    pub fn follows(&self, offset: u32) -> bool {
        self.length as usize == (self.total.saturating_sub(offset) as usize).min(PAGE)
    }
    /// The record as it crosses the system call.
    pub fn record(&self) -> &[u8] {
        // SAFETY: numbers and bytes without gaps between them.
        unsafe {
            core::slice::from_raw_parts((self as *const Self).cast(), core::mem::size_of::<Self>())
        }
    }
    pub fn record_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, and valid whatever the bytes are.
        unsafe {
            core::slice::from_raw_parts_mut(
                (self as *mut Self).cast(),
                core::mem::size_of::<Self>(),
            )
        }
    }
    /// A part begins and ends at any byte, also within a letter.
    pub fn bytes(&self) -> &[u8] {
        &self.text[..(self.length as usize).min(PAGE)]
    }
}
const _: () = assert!(core::mem::size_of::<Question>() == 32 + QUESTION_BYTES);
const _: () = assert!(core::mem::size_of::<Answer>() == 16 + PAGE);

/// Where an application writes its answer: what comes before the part is counted
/// and left out, and so is what no longer fits. Write the whole answer each time.
pub struct Page<'a> {
    out: &'a mut [u8],
    from: usize,
    total: usize,
}
impl<'a> Page<'a> {
    pub fn new(out: &'a mut [u8], from: usize) -> Self {
        Self {
            out,
            from,
            total: 0,
        }
    }
    /// The length of the whole answer.
    pub fn total(&self) -> usize {
        self.total
    }
    /// Take back what was written after the first `total` bytes.
    pub fn take_back(&mut self, total: usize) {
        self.total = self.total.min(total);
    }
    /// How much of it is on this page.
    pub fn written(&self) -> usize {
        self.total.saturating_sub(self.from).min(self.out.len())
    }
}
impl fmt::Write for Page<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let at = self.total;
        self.total += text.len();
        let skipped = self.from.saturating_sub(at).min(text.len());
        let place = (at + skipped).saturating_sub(self.from);
        if place < self.out.len() {
            let n = (text.len() - skipped).min(self.out.len() - place);
            self.out[place..place + n].copy_from_slice(&text.as_bytes()[skipped..skipped + n]);
        }
        Ok(())
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod native {
    use super::*;
    use crate::{abi::*, remote_work::Item};

    fn call(op: u64, a: u64, pointer: u64, length: usize) -> Result<u64, isize> {
        // SAFETY: every caller lends a record of its own for the call; the kernel
        // checks it and keeps no pointer.
        let code =
            unsafe { crate::raw::syscall(SYSCALL, [op, a, 0, pointer, length as u64]) } as isize;
        if code < 0 {
            Err(code)
        } else {
            Ok(code as u64)
        }
    }
    /// The window number `index`, from the top one, that answers questions.
    pub fn window(index: u64, item: &mut Item) -> Result<(), isize> {
        let size = core::mem::size_of::<Item>();
        call(op::WINDOW, index, item as *mut Item as u64, size).map(|_| ())
    }
    pub fn connect(item: &Item) -> Result<(), isize> {
        let size = core::mem::size_of::<Item>();
        call(op::CONNECT, 0, item as *const Item as u64, size).map(|_| ())
    }
    pub fn disconnect() {
        let _ = call(op::DISCONNECT, 0, 0, 0);
    }
    /// How long the connection still holds, if nobody asks.
    pub fn left() -> Result<u64, isize> {
        call(op::LEFT, 0, 0, 0)
    }
    /// The result is a ticket for `take`.
    pub fn ask(via: Via, question: &Question) -> Result<u64, isize> {
        let size = core::mem::size_of::<Question>();
        call(
            op::ASK,
            via as u64,
            question as *const Question as u64,
            size,
        )
    }
    /// None: the window has not answered yet.
    pub fn take(ticket: u64, answer: &mut Answer) -> Result<Option<()>, isize> {
        let size = core::mem::size_of::<Answer>();
        match call(op::TAKE, ticket, answer as *mut Answer as u64, size) {
            Ok(_) => Ok(Some(())),
            Err(SYSCALL_ERR_BUSY) => Ok(None),
            Err(error) => Err(error),
        }
    }
    pub fn cancel(ticket: u64) {
        let _ = call(op::CANCEL, ticket, 0, 0);
    }
    /// Whether the connected window's application takes changes.
    pub fn changes() -> bool {
        call(op::CHANGES, 0, 0, 0) == Ok(1)
    }
    /// Right after a press. The result is a ticket for `take`.
    pub fn change(change: &Change) -> Result<u64, isize> {
        let record = change.record();
        let pointer = record.as_ptr() as u64;
        call(op::CHANGE, change.kind.into(), pointer, record.len())
    }
    /// The question that waits for a window of this application, or
    /// `Some(false)` when it is a change that waits.
    pub fn next(question: &mut Question) -> Option<bool> {
        let size = core::mem::size_of::<Question>();
        let code = call(op::NEXT, 0, question as *mut Question as u64, size);
        code.ok().map(|kind| kind == 0)
    }
    pub fn next_change(change: &mut Change) -> bool {
        let record = change.record_mut();
        let pointer = record.as_mut_ptr() as u64;
        call(op::NEXT_CHANGE, 0, pointer, record.len()).is_ok()
    }
    pub fn reply(id: u64, answer: &Answer) -> Result<(), isize> {
        let size = core::mem::size_of::<Answer>();
        call(op::REPLY, id, answer as *const Answer as u64, size).map(|_| ())
    }
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub use native::*;

#[cfg(test)]
mod tests {
    use super::*;
    use core::fmt::Write;

    #[test]
    fn a_question_is_one_clean_line() {
        let question = Question::new("path R353 U5 — całość", 8192).unwrap();
        assert_eq!(question.text(), Some("path R353 U5 — całość"));
        assert_eq!(question.offset, 8192);
        for bad in ["", " help", "help ", "help\n", "a\u{7}b"] {
            assert!(Question::new(bad, 0).is_none(), "{bad:?}");
        }
        let mut long = [b'a'; QUESTION_BYTES + 1];
        let text = |bytes: &'static [u8]| core::str::from_utf8(bytes).unwrap();
        assert!(Question::new(text(&[b'a'; QUESTION_BYTES]), 0).is_some());
        assert!(Question::new(core::str::from_utf8(&long).unwrap(), 0).is_none());
        long[0] = b'b';
        let mut damaged = question;
        damaged.text[1] = 0xff;
        assert_eq!(damaged.text(), None);
        damaged = question;
        damaged.length = u32::MAX;
        assert_eq!(damaged.text(), None);
    }

    #[test]
    fn the_parts_of_an_answer_make_the_whole() {
        let words = ["net SYNC: 4 pins\n", "", "R353.2 ", "żółć", "\n"];
        let whole: usize = words.iter().map(|w| w.len()).sum();
        for size in [1, 3, 7, 64] {
            let mut all = [0; 64];
            let mut at = 0;
            loop {
                let mut part = [0; 64];
                let mut page = Page::new(&mut part[..size], at);
                for word in words {
                    page.write_str(word).unwrap();
                }
                assert_eq!(page.total(), whole);
                let n = page.written();
                assert_eq!(n, size.min(whole - at));
                all[at..at + n].copy_from_slice(&part[..n]);
                at += n;
                if at == whole {
                    break;
                }
            }
            assert_eq!(&all[..17], words[0].as_bytes());
            assert!(core::str::from_utf8(&all[..whole])
                .unwrap()
                .ends_with("żółć\n"));
        }
        let mut text = [0; 8];
        let mut page = Page::new(&mut text, 2);
        page.write_str("net wrong").unwrap();
        page.take_back(4);
        page.write_str("IN").unwrap();
        page.take_back(100);
        assert_eq!((page.total(), page.written()), (6, 4));
        assert_eq!(&text[..4], b"t IN");
        let mut page = Page::new(&mut [], 100);
        page.write_str("short").unwrap();
        assert_eq!((page.total(), page.written()), (5, 0));
    }

    #[test]
    fn a_part_has_the_length_of_what_is_left() {
        let mut answer = Answer::EMPTY;
        assert!(answer.follows(0) && answer.follows(7));
        (answer.total, answer.length) = (5000, PAGE as u32);
        assert!(answer.follows(0) && !answer.follows(4096));
        answer.length = 904;
        assert!(answer.follows(4096) && !answer.follows(0));
        answer.length = u32::MAX;
        assert_eq!(answer.bytes().len(), PAGE);
    }

    #[test]
    fn only_two_ways_are_known() {
        assert_eq!(Via::from_wire(1), Some(Via::Conversation));
        assert_eq!(Via::from_wire(2), Some(Via::RemoteWork));
        assert_eq!((Via::from_wire(0), Via::from_wire(3)), (None, None));
    }
}
