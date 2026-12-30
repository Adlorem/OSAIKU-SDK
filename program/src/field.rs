//! A line that is being written in, with a caret, a selection and the clipboard.
//!
//! In the markup it is a `ui-text-area` of one line. While it has the focus the program
//! keeps one [`Field`], gives it every event of that element, and shows it with
//! [`View::write_field`](crate::view::View::write_field). Enter, Escape, Tab, up and
//! down and a press elsewhere are for the program: look at the event before the field
//! gets it.
use alloc::{string::String, vec, vec::Vec};
use osaiku_runtime::text_line;
use osaiku_ui::{
    editing::Selection,
    input::{self, Event},
    text_area::edit,
};

/// What a letter of a secret looks like.
const DOT: char = '•';

pub struct Field {
    /// The element that shows it.
    pub id: u32,
    pub selection: Selection,
    /// It is shown as dots, and it cannot be copied.
    pub secret: bool,
    /// The first byte of what the last frame showed.
    pub(crate) left: usize,
    bytes: Vec<u8>,
    length: usize,
}
impl Field {
    /// With the caret at the end. `most` is in bytes, and `text` is cut to it.
    pub fn new(id: u32, text: &str, most: usize) -> Self {
        let length = text.floor_char_boundary(most);
        let mut bytes = vec![0; most];
        bytes[..length].copy_from_slice(&text.as_bytes()[..length]);
        Self {
            id,
            selection: Selection::at(length),
            secret: false,
            left: 0,
            bytes,
            length,
        }
    }
    /// The whole text is chosen, as in a line that has just got the focus: what is typed
    /// takes its place.
    pub fn chosen(mut self) -> Self {
        self.selection.anchor = 0;
        self
    }
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).unwrap_or_default()
    }
    /// A letter, a key or a press on this line. True when the text is another one now.
    pub fn event(&mut self, event: &Event) -> bool {
        match event.kind {
            input::CARET | input::SELECT => {
                let caret = self.byte(event.value.max(0) as usize);
                self.selection.caret = caret;
                if event.kind == input::CARET {
                    self.selection.anchor = caret;
                }
                return false;
            }
            input::EDIT if self.secret => {
                if matches!(edit::key(event.value), edit::COPY | edit::CUT) {
                    return false;
                }
            }
            _ => {}
        }
        let before = String::from(self.text());
        let edited = text_line::edit(&mut self.bytes, &mut self.length, self.selection, event);
        if let Some(selection) = edited {
            self.selection = selection;
        }
        self.text() != before
    }
    /// The byte of the text under this byte of what is seen.
    fn byte(&self, seen: usize) -> usize {
        let at = self.left + seen;
        if !self.secret {
            return self.text().floor_char_boundary(at);
        }
        let mut letters = self.text().char_indices();
        let letter = letters.nth(at / DOT.len_utf8());
        letter.map_or(self.length, |(byte, _)| byte)
    }
    /// The text as it is seen, and the anchor and the caret in it.
    pub(crate) fn seen(&self) -> (String, usize, usize) {
        let Selection { anchor, caret } = self.selection;
        if !self.secret {
            return (self.text().into(), anchor, caret);
        }
        let dots = |text: &str| -> String { text.chars().map(|_| DOT).collect() };
        let at = |byte| dots(&self.text()[..byte]).len();
        (dots(self.text()), at(anchor), at(caret))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: u32, value: i32) -> Event {
        Event {
            kind,
            value,
            ..Event::EMPTY
        }
    }
    #[test]
    fn what_is_typed_replaces_the_chosen_text() {
        let mut field = Field::new(1, "zażółć", 32).chosen();
        assert!(!field.event(&event(input::EDIT, edit::LEFT)));
        assert_eq!(field.selection, Selection::at(0));
        let mut field = field.chosen();
        field.selection.caret = field.text().len();
        assert!(field.event(&event(input::TEXT, 'ś' as i32)));
        assert_eq!((field.text(), field.selection), ("ś", Selection::at(2)));
        assert!(field.event(&event(input::ERASE, 0)));
        assert!(!field.event(&event(input::ERASE, 0)));
        assert_eq!(field.text(), "");
    }
    #[test]
    fn a_text_is_cut_between_letters() {
        assert_eq!(Field::new(1, "ąąą", 5).text(), "ąą");
    }
    #[test]
    fn a_secret_is_seen_as_dots_and_pressed_as_letters() {
        let mut field = Field::new(1, "aż1", 32).secret();
        assert_eq!(field.seen(), ("•••".into(), 9, 9));
        assert!(!field.event(&event(input::CARET, 6)));
        assert_eq!(field.selection, Selection::at(3));
        assert_eq!(field.seen(), ("•••".into(), 6, 6));
        field.event(&event(input::EDIT, edit::SELECT_ALL));
        assert!(!field.event(&event(input::EDIT, edit::CUT)));
        assert_eq!(field.text(), "aż1");
    }
}
