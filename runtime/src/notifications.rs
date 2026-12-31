//! Notifications: what an application has to tell the person while they look at
//! something else.
//!
//! An application takes part with `permission::NOTIFICATIONS`, which the person
//! sees when it is installed and can take back for this application in the
//! Package Manager. The system shows a notification for a few seconds, says
//! which application it comes from, and keeps the last [`CAPACITY`] of all
//! applications until the person deletes them or logs out. A press on its button
//! opens the application that sent it.
//!
//! The panel with the list needs `permission::NOTIFICATIONS_READ`.
use core::mem::size_of;

pub const SYSCALL: u64 = 435;
/// How many are kept. The oldest one makes room.
pub const CAPACITY: usize = 25;
pub const SOURCE_BYTES: usize = 64;
// Two bytes for most letters of many languages.
pub const TITLE_BYTES: usize = 96;
pub const DETAIL_BYTES: usize = 192;

/// What the system is asked for. All but the first need the right to read.
pub mod op {
    /// Tell the person [`super::Message`] r8. The result is 1, or 0 if they have
    /// switched the notifications of this application off.
    pub const POST: u64 = 1;
    /// The result is the revision of the list. [`super::List`] r8 is written
    /// unless rsi is that revision.
    pub const READ: u64 = 2;
    /// The person sees the list now.
    pub const SEEN: u64 = 3;
    /// Do what notification rsi offers.
    pub const ACT: u64 = 4;
    pub const DELETE: u64 = 5;
    pub const DELETE_ALL: u64 = 6;
}

/// What the button of a notification does.
pub mod offer {
    /// There is no such button.
    pub const NOTHING: u64 = 0;
    /// Show the folder with the new file.
    pub const FOLDER: u64 = 1;
    /// Show what applications wait for in the network panel.
    pub const CONSENTS: u64 = 2;
    /// Open the application that sent it.
    pub const APPLICATION: u64 = 3;
}

/// `text` in a field. One that is too long ends in dots, after a whole letter.
pub fn field<const N: usize>(text: &str) -> [u8; N] {
    const DOTS: &str = "…";
    let mut out = [0; N];
    if text.len() <= N {
        out[..text.len()].copy_from_slice(text.as_bytes());
        return out;
    }
    let mut end = N - DOTS.len();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let kept = text[..end].trim_end();
    for (to, from) in out.iter_mut().zip(kept.bytes().chain(DOTS.bytes())) {
        *to = from;
    }
    out
}
/// The text of a field: one line, up to the first zero.
pub fn text(field: &[u8]) -> Option<&str> {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    let text = core::str::from_utf8(&field[..end]).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

/// What an application posts.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Message {
    /// 1: with a sound, for what cannot wait.
    pub sound: u64,
    pub title: [u8; TITLE_BYTES],
    pub detail: [u8; DETAIL_BYTES],
}
impl Message {
    pub const EMPTY: Self = Self {
        sound: 0,
        title: [0; TITLE_BYTES],
        detail: [0; DETAIL_BYTES],
    };
    pub fn new(title: &str, detail: &str, sound: bool) -> Self {
        Self {
            sound: sound.into(),
            title: field(title),
            detail: field(detail),
        }
    }
    /// The title and the detail, which may be empty.
    pub fn labels(&self) -> Option<(&str, &str)> {
        let title = text(&self.title).filter(|title| !title.trim().is_empty())?;
        let detail = text(&self.detail)?;
        (self.sound <= 1).then_some((title, detail))
    }
}

/// One notification of the list.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Note {
    pub id: u64,
    /// Seconds since 1970 in UTC, or zero without a clock.
    pub utc: u64,
    /// 1 until the person has seen it.
    pub fresh: u64,
    /// See [`offer`].
    pub offer: u64,
    /// The name of the application, from the system and not from the sender.
    pub source: [u8; SOURCE_BYTES],
    pub title: [u8; TITLE_BYTES],
    pub detail: [u8; DETAIL_BYTES],
}
impl Note {
    pub const EMPTY: Self = Self {
        id: 0,
        utc: 0,
        fresh: 0,
        offer: offer::NOTHING,
        source: [0; SOURCE_BYTES],
        title: [0; TITLE_BYTES],
        detail: [0; DETAIL_BYTES],
    };
}
/// The newest one first.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct List {
    pub count: u64,
    pub notes: [Note; CAPACITY],
}
impl List {
    pub const EMPTY: Self = Self {
        count: 0,
        notes: [Note::EMPTY; CAPACITY],
    };
    pub fn notes(&self) -> &[Note] {
        &self.notes[..(self.count as usize).min(CAPACITY)]
    }
}
// Numbers and bytes without gaps between them.
const _: () = assert!(size_of::<Message>() == 8 + TITLE_BYTES + DETAIL_BYTES);
const _: () = assert!(size_of::<Note>() == 32 + SOURCE_BYTES + TITLE_BYTES + DETAIL_BYTES);
const _: () = assert!(size_of::<List>() == 8 + CAPACITY * size_of::<Note>());

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod native {
    use super::*;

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
    /// Tell the person something. A text that is too long ends in dots.
    /// False: they do not want the notifications of this application.
    pub fn post(title: &str, detail: &str, sound: bool) -> Result<bool, isize> {
        let message = Message::new(title, detail, sound);
        let pointer = &message as *const Message as u64;
        call(op::POST, 0, pointer, size_of::<Message>()).map(|told| told != 0)
    }
    /// The revision of the list, which is only copied if it is not `known`.
    pub fn read(known: u64, list: &mut List) -> Result<u64, isize> {
        call(op::READ, known, list as *mut List as u64, size_of::<List>())
    }
    pub fn seen() -> Result<(), isize> {
        call(op::SEEN, 0, 0, 0).map(|_| ())
    }
    /// The notification stays in the list.
    pub fn act(id: u64) -> Result<(), isize> {
        call(op::ACT, id, 0, 0).map(|_| ())
    }
    pub fn delete(id: u64) -> Result<(), isize> {
        call(op::DELETE, id, 0, 0).map(|_| ())
    }
    pub fn delete_all() -> Result<(), isize> {
        call(op::DELETE_ALL, 0, 0, 0).map(|_| ())
    }
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub use native::*;

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn a_long_text_ends_in_dots_after_a_whole_letter() {
        let full = "ż".repeat(TITLE_BYTES / 2);
        assert_eq!(Message::new(&full, "", true).labels(), Some((&*full, "")));
        // An odd number of bytes is left before the dots: one of the last letter's two.
        let message = Message::new(&std::format!("{full}a"), "", true);
        let dotted = std::format!("{}…", "ż".repeat(TITLE_BYTES / 2 - 2));
        assert_eq!(message.labels(), Some((&*dotted, "")));
        // And not after a space.
        let words = std::format!("{} {}", "a".repeat(DETAIL_BYTES - 4), "b".repeat(9));
        let message = Message::new("a", &words, false);
        let dotted = std::format!("{}…", "a".repeat(DETAIL_BYTES - 4));
        assert_eq!(message.labels(), Some(("a", &*dotted)));
    }
    #[test]
    fn a_message_is_two_clean_lines_with_a_title() {
        for (title, detail) in [("", "detail"), ("  ", ""), ("a\nb", ""), ("a", "\u{7}")] {
            assert_eq!(
                Message::new(title, detail, false).labels(),
                None,
                "{title:?}"
            );
        }
        let mut damaged = Message::new("Title", "Detail", false);
        assert_eq!(damaged.labels(), Some(("Title", "Detail")));
        damaged.sound = 2;
        assert_eq!(damaged.labels(), None);
        damaged.sound = 1;
        damaged.title[1] = 0xff;
        assert_eq!(damaged.labels(), None);
    }
    #[test]
    fn a_damaged_count_shows_no_more_than_there_is() {
        let mut list = List::EMPTY;
        list.count = u64::MAX;
        assert_eq!(list.notes().len(), CAPACITY);
        list.count = 0;
        assert!(list.notes().is_empty());
    }
}
