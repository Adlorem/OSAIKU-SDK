//! A text of one line that is written in a `ui-text-area`, with a caret, a
//! selection and the clipboard: a new name in its row, an address. The program
//! keeps the text and shows the part from [`line_left`] on; Enter
//! (`edit::NEWLINE`), Escape (`edit::ESCAPE`) and a press elsewhere
//! (`edit::AWAY`) are for the program to answer.
//!
//! [`line_left`]: osaiku_ui::text_area::line_left
use crate::clipboard;
use osaiku_ui::{
    editing::{self, Selection},
    input::{self, Event},
    text_area::{self, edit},
    MAX_LEAF_TEXT,
};

/// Apply one key to the text in the first `len` of these bytes. The answer is
/// the selection after it, or `None` when the key changes nothing here. What
/// does not fit is left out as a whole: half of a name or an address would be
/// another one.
pub fn edit(
    bytes: &mut [u8],
    len: &mut usize,
    mut selection: Selection,
    event: &Event,
) -> Option<Selection> {
    let text = core::str::from_utf8(bytes.get(..*len)?).ok()?;
    let mut letter = [0; 4];
    let mut line = [0; MAX_LEAF_TEXT];
    let key = edit::key(event.value);
    // Of a text of one line only the direction counts.
    let step = |to: i32| {
        let to = to | event.value & edit::CONTROL;
        text_area::motion(text, selection.caret, to, 0, 1, &mut None)
    };
    let insert = match event.kind {
        input::TEXT => char::from_u32(event.value as u32)
            .filter(|c| !c.is_control())?
            .encode_utf8(&mut letter),
        input::ERASE => {
            if selection.range().is_empty() {
                selection.anchor = step(edit::LEFT);
            }
            ""
        }
        input::EDIT => match key {
            edit::CUT | edit::COPY => {
                let chosen = text.get(selection.range())?;
                if chosen.is_empty() || clipboard::write(chosen).is_err() || key == edit::COPY {
                    return None;
                }
                ""
            }
            edit::PASTE => pasted(&mut line)?,
            edit::DELETE => {
                if selection.range().is_empty() {
                    selection.anchor = step(edit::RIGHT);
                }
                ""
            }
            edit::SELECT_ALL => {
                return Some(Selection {
                    anchor: 0,
                    caret: *len,
                })
            }
            edit::LEFT | edit::RIGHT | edit::HOME | edit::END => {
                let extend = event.value & edit::SHIFT != 0;
                let range = selection.range();
                let caret = match key {
                    edit::LEFT if !extend && !range.is_empty() => range.start,
                    edit::RIGHT if !extend && !range.is_empty() => range.end,
                    _ => step(key),
                };
                return Some(Selection {
                    caret,
                    anchor: if extend { selection.anchor } else { caret },
                });
            }
            _ => return None,
        },
        _ => return None,
    };
    let (length, selection) = editing::replace_selection(bytes, *len, selection, insert).ok()?;
    *len = length;
    Some(selection)
}
/// What is in the clipboard, as one line.
#[inline(never)]
fn pasted(line: &mut [u8]) -> Option<&str> {
    let mut room = [0; MAX_LEAF_TEXT];
    let pasted = clipboard::read(&mut room).ok().filter(|p| p.whole)?;
    let mut len = 0;
    for c in pasted.line() {
        len += c.encode_utf8(line.get_mut(len..len + c.len_utf8())?).len();
    }
    core::str::from_utf8(&line[..len])
        .ok()
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{string::String, vec, vec::Vec};

    struct Line {
        bytes: Vec<u8>,
        len: usize,
        selection: Selection,
    }
    impl Line {
        fn new(text: &str, anchor: usize, caret: usize) -> Self {
            let mut bytes = vec![0; 24];
            bytes[..text.len()].copy_from_slice(text.as_bytes());
            let (len, selection) = (text.len(), Selection { anchor, caret });
            Self {
                bytes,
                len,
                selection,
            }
        }
        fn key(&mut self, kind: u32, value: i32) -> bool {
            let event = Event {
                kind,
                value,
                ..Event::EMPTY
            };
            let done = edit(&mut self.bytes, &mut self.len, self.selection, &event);
            self.selection = done.unwrap_or(self.selection);
            done.is_some()
        }
        fn write(&mut self, text: &str) {
            for c in text.chars() {
                assert!(self.key(input::TEXT, c as i32));
            }
        }
        /// The text, with `[` and `]` around what is selected and `|` where the
        /// caret stands.
        fn shown(&self) -> String {
            let mut out = String::from(core::str::from_utf8(&self.bytes[..self.len]).unwrap());
            let range = self.selection.range();
            if range.is_empty() {
                out.insert(range.start, '|');
            } else {
                out.insert(range.end, ']');
                out.insert(range.start, '[');
            }
            out
        }
    }

    #[test]
    fn typing_replaces_what_is_selected() {
        let mut line = Line::new("zdjęcie.png", 0, 8);
        assert_eq!(line.shown(), "[zdjęcie].png");
        line.write("żuk");
        assert_eq!(line.shown(), "żuk|.png");
        assert!(line.key(input::ERASE, 0));
        assert_eq!(line.shown(), "żu|.png");
        assert!(line.key(input::EDIT, edit::HOME));
        assert!(line.key(input::EDIT, edit::DELETE));
        assert_eq!(line.shown(), "|u.png");
        // Enter, Escape, the page keys and a press elsewhere are the program's.
        for other in [
            edit::NEWLINE,
            edit::ESCAPE,
            edit::AWAY,
            edit::TAB,
            edit::UP,
            edit::PAGE_DOWN,
        ] {
            assert!(!line.key(input::EDIT, other));
        }
        assert!(!line.key(input::TEXT, 7));
        assert_eq!(line.shown(), "|u.png");
    }
    #[test]
    fn the_caret_goes_by_letters_and_words_and_selects_with_shift() {
        let mut line = Line::new("lato nad morzem", 0, 0);
        assert!(line.key(input::EDIT, edit::RIGHT | edit::CONTROL));
        assert_eq!(line.shown(), "lato |nad morzem");
        assert!(line.key(input::EDIT, edit::RIGHT | edit::CONTROL | edit::SHIFT));
        assert_eq!(line.shown(), "lato [nad ]morzem");
        // Without Shift the caret goes to the end of the selection.
        assert!(line.key(input::EDIT, edit::LEFT));
        assert_eq!(line.shown(), "lato |nad morzem");
        assert!(line.key(input::EDIT, edit::END | edit::SHIFT));
        assert!(line.key(input::ERASE, 0));
        assert_eq!(line.shown(), "lato |");
        assert!(line.key(input::EDIT, edit::SELECT_ALL));
        assert_eq!(line.shown(), "[lato ]");
        assert!(line.key(input::EDIT, edit::DELETE));
        assert_eq!(line.shown(), "|");
        assert!(line.key(input::ERASE, 0) && line.len == 0);
    }
    #[test]
    fn pasting_no_printable_letters_leaves_the_selection_intact() {
        for empty in ["", "\r\n\t", "\0\u{7f}"] {
            let mut line = Line::new("raport.txt", 0, 6);
            if !empty.is_empty() {
                clipboard::write(empty).unwrap();
            }
            assert!(!line.key(input::EDIT, edit::PASTE));
            assert_eq!(line.shown(), "[raport].txt");
        }
    }

    #[test]
    fn a_selection_goes_through_the_clipboard_and_too_much_is_left_out() {
        let mut line = Line::new("jeden dwa", 0, 5);
        assert!(!line.key(input::EDIT, edit::COPY));
        assert!(line.key(input::EDIT, edit::CUT));
        assert_eq!(line.shown(), "| dwa");
        assert!(line.key(input::EDIT, edit::END));
        assert!(line.key(input::EDIT, edit::PASTE));
        assert_eq!(line.shown(), " dwajeden|");
        clipboard::write("trzy\r\ncztery\n").unwrap();
        assert!(line.key(input::EDIT, edit::PASTE));
        assert_eq!(line.shown(), " dwajedentrzy cztery|");
        assert!(!line.key(input::EDIT, edit::PASTE), "24 bytes are full");
        assert_eq!(line.shown(), " dwajedentrzy cztery|");
        // With nothing selected there is nothing to cut.
        assert!(!line.key(input::EDIT, edit::CUT));
    }
}
