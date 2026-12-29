//! The clipboard of the system: one piece of text that a person copies in one
//! program and pastes in any other.
//!
//! A program reaches it only as the answer to the person: once after Ctrl+C,
//! Ctrl+X or Ctrl+V in its window, or after a press on a control there whose
//! action is `copy`, `cut` or `paste` ([`osaiku_ui::input::Event::clipboard`]).
//! No program can look into it or replace what is there on its own. It is empty
//! after a login, and locking the screen keeps it for the same person.
//!
//! Fields of one line need nothing of this but
//! [`crate::hosted::WindowApplication::field`]: the runtime pastes, copies and
//! cuts there.
use crate::abi::{SYSCALL_ERR_INVALID_STATE, SYSCALL_ERR_LIMIT_EXCEEDED};
use osaiku_ui::{
    input::{Event, ERASE, TEXT},
    text_area::edit,
};

pub const SYSCALL: u64 = 440;
/// The longest text that it holds.
pub const MAX_BYTES: usize = 1024 * 1024;
/// How long after the press a program can still use it.
pub const PATIENCE_MS: u64 = 5_000;
/// In rdi. The text is rdx bytes at rsi.
pub mod op {
    /// The length of the whole text, of which as much is copied as there is room.
    pub const READ: u64 = 1;
    pub const WRITE: u64 = 2;
}

/// What the clipboard holds, as far as there was room for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pasted<'a> {
    pub text: &'a str,
    pub whole: bool,
}
impl<'a> Pasted<'a> {
    /// A text of `total` bytes of which `out` has the first ones.
    pub fn new(out: &'a [u8], total: usize) -> Result<Self, isize> {
        let whole = total <= out.len();
        let out = &out[..total.min(out.len())];
        let text = match core::str::from_utf8(out) {
            Ok(text) => text,
            // The room ended within a character.
            Err(error) if !whole && error.error_len().is_none() => {
                core::str::from_utf8(&out[..error.valid_up_to()])
                    .map_err(|_| SYSCALL_ERR_INVALID_STATE)?
            }
            Err(_) => return Err(SYSCALL_ERR_INVALID_STATE),
        };
        Ok(Self { text, whole })
    }
    /// The same for an editor of many lines: every break is `'\n'`, and nothing
    /// but tabs is left of the other control characters.
    pub fn lines(out: &'a mut [u8], total: usize) -> Result<Self, isize> {
        let Pasted { text, whole } = Pasted::new(out, total)?;
        let (length, mut kept, mut before) = (text.len(), 0, 0);
        for i in 0..length {
            let paired = before == b'\r' && out[i] == b'\n';
            before = out[i];
            let byte = if before == b'\r' { b'\n' } else { before };
            if !paired && (!byte.is_ascii_control() || matches!(byte, b'\n' | b'\t')) {
                out[kept] = byte;
                kept += 1;
            }
        }
        let text = core::str::from_utf8(&out[..kept]).map_err(|_| SYSCALL_ERR_INVALID_STATE)?;
        Ok(Self { text, whole })
    }
    /// The characters for a field of one line: a break or a tab becomes a space,
    /// and those at either end go.
    pub fn line(&self) -> impl Iterator<Item = char> + 'a {
        let space = |c: char| matches!(c, '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}');
        let mut before = ' ';
        self.text.trim_matches(space).chars().filter_map(move |c| {
            let paired = before == '\r' && c == '\n';
            before = c;
            match c {
                _ if paired => None,
                c if space(c) => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            }
        })
    }
}

/// What a [`osaiku_ui::input::FIELD`] event comes to in its field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field<'a> {
    /// The text is in the clipboard, or there was nothing to do.
    Same,
    /// So many characters were cut.
    Erased(usize),
    Typed(Pasted<'a>),
}
impl<'a> Field<'a> {
    /// The keys that the person could have pressed instead of `event`.
    pub fn keys(self, event: Event) -> impl Iterator<Item = Event> + 'a {
        let (erased, pasted) = match self {
            Self::Same => (0, None),
            Self::Erased(letters) => (letters, None),
            Self::Typed(pasted) => (0, Some(pasted)),
        };
        let key = move |kind, value| Event {
            kind,
            value,
            ..event
        };
        let typed = pasted.into_iter().flat_map(|pasted| pasted.line());
        core::iter::repeat_n(key(ERASE, 0), erased).chain(typed.map(move |c| key(TEXT, c as i32)))
    }
}

/// Do what a [`osaiku_ui::input::FIELD`] event with this value asks for in a
/// field with `text`. `room` is for what is pasted. The keys of the result do
/// the rest.
pub fn field<'a>(value: i32, text: Option<&str>, room: &'a mut [u8]) -> Field<'a> {
    if value == edit::PASTE {
        return read(room).map_or(Field::Same, Field::Typed);
    }
    match text.filter(|text| !text.is_empty()) {
        Some(text) if write(text).is_ok() && value == edit::CUT => {
            Field::Erased(text.chars().count())
        }
        _ => Field::Same,
    }
}
/// The text for the answer to a paste, once.
pub fn read(out: &mut [u8]) -> Result<Pasted<'_>, isize> {
    let total = system::read(out)?;
    Pasted::new(out, total)
}
/// The same for an editor of many lines, see [`Pasted::lines`].
pub fn read_lines(out: &mut [u8]) -> Result<Pasted<'_>, isize> {
    let total = system::read(out)?;
    Pasted::lines(out, total)
}
/// Keep `text` as the answer to a copy or a cut, once. Without room for all of
/// it nothing changes.
pub fn write(text: &str) -> Result<(), isize> {
    if text.len() > MAX_BYTES {
        return Err(SYSCALL_ERR_LIMIT_EXCEEDED);
    }
    system::write(text)
}

#[cfg(target_os = "none")]
mod system {
    use super::{op, SYSCALL};

    fn call(op: u64, pointer: u64, length: usize) -> Result<usize, isize> {
        // SAFETY: the callers lend the bytes for the call; the kernel checks them
        // and keeps no pointer.
        let code =
            unsafe { crate::raw::syscall(SYSCALL, [op, pointer, length as u64, 0, 0]) } as isize;
        usize::try_from(code).map_err(|_| code)
    }
    pub fn read(out: &mut [u8]) -> Result<usize, isize> {
        call(op::READ, out.as_mut_ptr() as u64, out.len())
    }
    pub fn write(text: &str) -> Result<(), isize> {
        call(op::WRITE, text.as_ptr() as u64, text.len()).map(|_| ())
    }
}
/// The boot programs share this crate; they have no clipboard and no `std`.
#[cfg(target_os = "uefi")]
mod system {
    use super::SYSCALL_ERR_INVALID_STATE;

    pub fn read(_: &mut [u8]) -> Result<usize, isize> {
        Err(SYSCALL_ERR_INVALID_STATE)
    }
    pub fn write(_: &str) -> Result<(), isize> {
        Err(SYSCALL_ERR_INVALID_STATE)
    }
}
/// For the tests of a program: one clipboard in each thread, open at any time.
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
mod system {
    extern crate std;
    use std::{cell::RefCell, string::String, thread_local};

    thread_local!(static TEXT: RefCell<String> = const { RefCell::new(String::new()) });

    pub fn read(out: &mut [u8]) -> Result<usize, isize> {
        TEXT.with_borrow(|text| {
            let part = text.len().min(out.len());
            out[..part].copy_from_slice(&text.as_bytes()[..part]);
            Ok(text.len())
        })
    }
    pub fn write(text: &str) -> Result<(), isize> {
        TEXT.set(text.into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn a_text_longer_than_the_room_ends_at_a_whole_character() {
        let text = "Zażółć";
        assert_eq!(
            Pasted::new(text.as_bytes(), text.len()),
            Ok(Pasted { text, whole: true })
        );
        let cut = Pasted::new(&text.as_bytes()[..3], text.len()).unwrap();
        assert_eq!((cut.text, cut.whole), ("Za", false));
        assert!(Pasted::new(b"a\xff", 2).is_err());
        assert!(Pasted::new(b"a\xffb", 9).is_err());
        assert_eq!(Pasted::new(&[7; 4], 0).unwrap().text, "");
    }
    #[test]
    fn a_field_of_one_line_gets_one_line() {
        let line = |text| {
            Pasted { text, whole: true }
                .line()
                .collect::<std::string::String>()
        };
        assert_eq!(line("ulica 7\r\nPoznań\r\n"), "ulica 7 Poznań");
        assert_eq!(line("\n\ta\tb\n\nc\u{7}\n"), "a b  c");
        assert_eq!(line(" a "), " a ");
        assert_eq!(line("\r\n"), "");
    }
    #[test]
    fn an_editor_gets_lines_and_tabs_only() {
        let lines = |text: &str| {
            let mut bytes = std::vec::Vec::from(text);
            let total = bytes.len();
            std::string::String::from(Pasted::lines(&mut bytes, total).unwrap().text)
        };
        assert_eq!(lines("a\r\nż\rb\n\n\tc\0\u{1b}"), "a\nż\nb\n\n\tc");
        assert_eq!(lines("\r\r\n"), "\n\n");
        let mut room = *b"a\r\n\xc5";
        let cut = Pasted::lines(&mut room, 90).unwrap();
        assert_eq!((cut.text, cut.whole), ("a\n", false));
    }
    #[test]
    fn a_text_goes_from_one_field_to_another() {
        let mut room = [0; 16];
        assert_eq!(field(edit::COPY, Some(""), &mut room), Field::Same);
        assert_eq!(field(edit::CUT, None, &mut room), Field::Same);
        assert_eq!(field(edit::CUT, Some("żuk"), &mut room), Field::Erased(3));
        assert_eq!(field(edit::COPY, Some("a\nb"), &mut room), Field::Same);
        let (text, whole) = ("a\nb", true);
        let typed = Field::Typed(Pasted { text, whole });
        assert_eq!(field(edit::PASTE, Some("c"), &mut room), typed);
        let long = std::string::String::from_utf8(std::vec![b'a'; MAX_BYTES + 1]).unwrap();
        assert_eq!(write(&long), Err(SYSCALL_ERR_LIMIT_EXCEEDED));
    }
    #[test]
    fn a_field_is_changed_by_ordinary_keys() {
        let event = Event {
            element: 7,
            ..Event::EMPTY
        };
        let keys = |field: Field<'_>| {
            field
                .keys(event)
                .map(|e| (e.element, e.kind, e.value))
                .collect::<std::vec::Vec<_>>()
        };
        assert!(keys(Field::Same).is_empty());
        assert_eq!(keys(Field::Erased(2)), [(7, ERASE, 0); 2]);
        let (text, whole) = ("ż\n7\n", true);
        let typed = [(7, TEXT, 'ż' as i32), (7, TEXT, 32), (7, TEXT, '7' as i32)];
        assert_eq!(keys(Field::Typed(Pasted { text, whole })), typed);
    }
}
