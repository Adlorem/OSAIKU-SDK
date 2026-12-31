//! The clipboard of the system: what a person copies in one program and pastes in
//! any other. That is a text, and beside it the same with its look, or a picture.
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
/// The most bytes of one call. A longer form comes and goes in several of them, which
/// begin at multiples of this.
pub const PIECE: usize = MAX_BYTES;
/// What one copy can have at the same time. A program that pastes takes the one that
/// suits it best. All of them come from other programs: nobody has looked into them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Form {
    /// Plain text, UTF-8. Whoever copies a text should give it in this form too.
    Text,
    /// The same text with its look, or a table: a piece of HTML in UTF-8, without
    /// scripts and with nothing that has to be loaded from anywhere.
    Html,
    /// A picture as a PNG file.
    Picture,
}
impl Form {
    pub const ALL: [Self; 3] = [Self::Text, Self::Html, Self::Picture];
    /// The most bytes of this form.
    pub const fn limit(self) -> usize {
        match self {
            Self::Text => MAX_BYTES,
            Self::Html => 4 * 1024 * 1024,
            Self::Picture => 16 * 1024 * 1024,
        }
    }
    pub fn decode(value: u64) -> Option<Self> {
        Self::ALL.get(usize::try_from(value).ok()?).copied()
    }
}
/// How long after the press a program can still use it.
pub const PATIENCE_MS: u64 = 5_000;
/// In rdi, with the [`Form`] from bit [`op::FORM`] on. rdx bytes at rsi are the part of
/// it that begins at r8. When something is written, r9 is the length of the whole form.
pub mod op {
    /// Begin to paste. The answer is the length of the whole form, of which as much is
    /// copied as there is room, but no more than to the end of the piece.
    pub const READ: u64 = 1;
    /// Begin to copy. With the last byte of the form everything else is gone.
    pub const WRITE: u64 = 2;
    /// Another form or another piece in the same paste.
    pub const READ_MORE: u64 = 3;
    /// The next piece, or another form of the same copy.
    pub const WRITE_MORE: u64 = 4;
    pub const FORM: u32 = 8;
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
    let total = read_form(op::READ, Form::Text, out)?;
    Pasted::new(out, total)
}
/// The same for an editor of many lines, see [`Pasted::lines`].
pub fn read_lines(out: &mut [u8]) -> Result<Pasted<'_>, isize> {
    let total = read_form(op::READ, Form::Text, out)?;
    Pasted::lines(out, total)
}
/// The answer to a paste of a program that takes more than text.
/// `osaiku_program::clip::Clip` gives all of it at once.
pub struct Paste(());
impl Paste {
    /// Once for each press, and all that belongs to it within seconds.
    pub fn begin() -> Result<Self, isize> {
        read_form(op::READ, Form::Text, &mut []).map(|_| Self(()))
    }
    /// 0 when the program that copied gave no such form.
    pub fn length(&self, form: Form) -> Result<usize, isize> {
        self.read(form, &mut [])
    }
    /// The first bytes of the form, as many as there is room for, and its length.
    pub fn read(&self, form: Form, out: &mut [u8]) -> Result<usize, isize> {
        read_form(op::READ_MORE, form, out)
    }
}
fn read_form(op: u64, form: Form, out: &mut [u8]) -> Result<usize, isize> {
    let (first, rest) = out.split_at_mut(out.len().min(PIECE));
    let total = system::read(op, form, 0, first)?;
    for (i, piece) in rest.chunks_mut(PIECE).enumerate() {
        let offset = (i + 1) * PIECE;
        if offset >= total {
            break;
        }
        // Another copy since then, or the press was too long ago.
        if system::read(op::READ_MORE, form, offset, piece)? != total {
            return Err(SYSCALL_ERR_INVALID_STATE);
        }
    }
    Ok(total)
}
/// Keep `text` as the answer to a copy or a cut, once. Without room for all of
/// it nothing changes.
pub fn write(text: &str) -> Result<(), isize> {
    write_forms(&[(Form::Text, text.as_bytes())])
}
/// The same with several forms of one thing. The first one replaces everything that was
/// there. When a later one fails, those before it stay.
pub fn write_forms(forms: &[(Form, &[u8])]) -> Result<(), isize> {
    let fits = |(form, bytes): &(Form, &[u8])| (1..=form.limit()).contains(&bytes.len());
    if forms.is_empty() || !forms.iter().all(fits) {
        return Err(SYSCALL_ERR_LIMIT_EXCEEDED);
    }
    let mut op = op::WRITE;
    for (form, bytes) in forms {
        for (i, piece) in bytes.chunks(PIECE).enumerate() {
            system::write(op, *form, i * PIECE, piece, bytes.len())?;
            op = op::WRITE_MORE;
        }
    }
    Ok(())
}

#[cfg(target_os = "none")]
mod system {
    use super::{op, Form, SYSCALL};

    fn call(op: u64, form: Form, bytes: [u64; 2], place: [usize; 2]) -> Result<usize, isize> {
        let ([pointer, length], [offset, total]) = (bytes, place);
        let op = op | (form as u64) << op::FORM;
        // SAFETY: the callers lend the bytes for the call; the kernel checks them
        // and keeps no pointer.
        let code = unsafe {
            crate::raw::syscall(SYSCALL, [op, pointer, length, offset as u64, total as u64])
        } as isize;
        usize::try_from(code).map_err(|_| code)
    }
    pub fn read(op: u64, form: Form, offset: usize, out: &mut [u8]) -> Result<usize, isize> {
        let room = [out.as_mut_ptr() as u64, out.len() as u64];
        call(op, form, room, [offset, 0])
    }
    pub fn write(
        op: u64,
        form: Form,
        offset: usize,
        piece: &[u8],
        total: usize,
    ) -> Result<(), isize> {
        let bytes = [piece.as_ptr() as u64, piece.len() as u64];
        call(op, form, bytes, [offset, total]).map(|_| ())
    }
}
/// The boot programs share this crate; they have no clipboard and no `std`.
#[cfg(target_os = "uefi")]
mod system {
    use super::{Form, SYSCALL_ERR_INVALID_STATE};

    pub fn read(_: u64, _: Form, _: usize, _: &mut [u8]) -> Result<usize, isize> {
        Err(SYSCALL_ERR_INVALID_STATE)
    }
    pub fn write(_: u64, _: Form, _: usize, _: &[u8], _: usize) -> Result<(), isize> {
        Err(SYSCALL_ERR_INVALID_STATE)
    }
}
/// For the tests of a program: one clipboard in each thread, open at any time.
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
mod system {
    extern crate std;
    use super::{op, Form};
    use std::{cell::RefCell, thread_local, vec::Vec};

    thread_local!(static FORMS: RefCell<[Vec<u8>; 3]> = const { RefCell::new([const { Vec::new() }; 3]) });

    pub fn read(_: u64, form: Form, offset: usize, out: &mut [u8]) -> Result<usize, isize> {
        FORMS.with_borrow(|forms| {
            let bytes = &forms[form as usize];
            let part = &bytes[offset.min(bytes.len())..];
            let part = &part[..part.len().min(out.len())];
            out[..part.len()].copy_from_slice(part);
            Ok(bytes.len())
        })
    }
    pub fn write(op: u64, form: Form, offset: usize, piece: &[u8], _: usize) -> Result<(), isize> {
        FORMS.with_borrow_mut(|forms| {
            if op == op::WRITE {
                forms.iter_mut().for_each(Vec::clear);
            }
            forms[form as usize].truncate(offset);
            forms[form as usize].extend_from_slice(piece);
        });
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
    fn a_copy_has_several_forms_and_the_next_one_has_none_of_them() {
        let html = std::vec![b'h'; PIECE + 7];
        let forms = [(Form::Text, &b"abc"[..]), (Form::Html, &html)];
        write_forms(&forms).unwrap();
        let paste = Paste::begin().unwrap();
        assert_eq!(paste.length(Form::Html), Ok(PIECE + 7));
        assert_eq!(paste.length(Form::Picture), Ok(0));
        let mut out = std::vec![0; PIECE + 7];
        assert_eq!(paste.read(Form::Html, &mut out), Ok(PIECE + 7));
        assert!(out == html);
        let mut room = [0; 9];
        assert_eq!(read(&mut room).unwrap().text, "abc");
        // Nothing is no form, and one that is too long ends all of it.
        let long = std::vec![0; Form::Html.limit() + 1];
        for wrong in [&[][..], &long] {
            let forms = [(Form::Text, &b"x"[..]), (Form::Html, wrong)];
            assert_eq!(write_forms(&forms), Err(SYSCALL_ERR_LIMIT_EXCEEDED));
        }
        assert_eq!(read(&mut room).unwrap().text, "abc");
        write_forms(&[(Form::Picture, b"png")]).unwrap();
        let paste = Paste::begin().unwrap();
        let lengths = Form::ALL.map(|form| paste.length(form).unwrap());
        assert_eq!(lengths, [0, 0, 3]);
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
