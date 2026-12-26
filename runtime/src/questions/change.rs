//! A change of a shared window's data that the person has approved: the Assistant
//! shows the text, the person presses its button, and the application puts the
//! text into its own document. An agent cannot do that by itself, as the system
//! takes a change only right after such a press. It carries the change once and
//! never repeats it.
//!
//! An application takes part with `permission::AGENT_CHANGES`, which the person
//! sees when it is installed, and with `hosted::WindowApplication::change`.

/// The longest answer of the Assistant.
pub const CHANGE_BYTES: usize = 8 * 1024;

/// What the application is asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Act<'a> {
    /// Put the text where the cursor is. What is selected stays.
    Insert(&'a str),
    /// Take back the last text that came this way, if nothing else has changed.
    Undo,
}
impl Act<'_> {
    pub const INSERT: u32 = 1;
    pub const UNDO: u32 = 2;
}

/// What came of it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub enum Outcome {
    Done = 1,
    /// The data are not those that the person has seen. Nothing has changed.
    Outdated = 2,
    /// There is no room for it. Nothing has changed.
    Full = 3,
    /// Not in this state of the window, or not at all. Nothing has changed.
    Refused = 4,
}
impl Outcome {
    pub fn from_wire(value: u64) -> Option<Self> {
        [Self::Done, Self::Outdated, Self::Full, Self::Refused]
            .into_iter()
            .find(|outcome| *outcome as u64 == value)
    }
}

/// A change on its way. The system fills in the first three numbers.
#[repr(C)]
pub struct Change {
    pub id: u64,
    pub window: u64,
    pub incarnation: u64,
    /// The number that came with the window's answer before the person was asked.
    pub revision: u64,
    pub kind: u32,
    pub length: u32,
    pub text: [u8; CHANGE_BYTES],
}
const _: () = assert!(core::mem::size_of::<Change>() == 40 + CHANGE_BYTES);
impl Change {
    pub const EMPTY: Self = Self {
        id: 0,
        window: 0,
        incarnation: 0,
        revision: 0,
        kind: 0,
        length: 0,
        text: [0; CHANGE_BYTES],
    };
    /// False, and nothing in it, when the text is none for a document.
    pub fn insert(&mut self, text: &str, revision: u64) -> bool {
        self.clear();
        let Some(place) = self.text.get_mut(..text.len()) else {
            return false;
        };
        place.copy_from_slice(text.as_bytes());
        (self.kind, self.length, self.revision) = (Act::INSERT, text.len() as u32, revision);
        let good = self.act().is_some();
        if !good {
            self.clear();
        }
        good
    }
    pub fn undo(&mut self) {
        self.clear();
        self.kind = Act::UNDO;
    }
    pub fn clear(&mut self) {
        self.text.fill(0);
        (self.id, self.window, self.incarnation) = (0, 0, 0);
        (self.kind, self.length, self.revision) = (0, 0, 0);
    }
    /// None: no change that anybody could have approved.
    pub fn act(&self) -> Option<Act<'_>> {
        match self.kind {
            Act::INSERT => {
                let text = core::str::from_utf8(self.text.get(..self.length as usize)?).ok()?;
                let shown = |c: char| !c.is_control() || matches!(c, '\n' | '\t');
                (!text.trim().is_empty() && text.chars().all(shown)).then_some(Act::Insert(text))
            }
            Act::UNDO if self.length == 0 => Some(Act::Undo),
            _ => None,
        }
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
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn a_change_is_text_that_a_person_can_read() {
        let mut change = std::boxed::Box::new(Change::EMPTY);
        assert_eq!(change.act(), None);
        let text = "Pamięć: 5,1 GB\n\tz 16 GB";
        assert!(change.insert(text, 7));
        assert_eq!(
            (change.act(), change.revision),
            (Some(Act::Insert(text)), 7)
        );
        for bad in ["", " \n", "a\u{7}b", "a\rb", "a\u{1b}[31m"] {
            assert!(!change.insert(bad, 7), "{bad:?}");
            assert_eq!((change.act(), change.revision), (None, 0));
        }
        let long = "ż".repeat(CHANGE_BYTES / 2);
        assert!(change.insert(&long, 1));
        assert!(!change.insert(&(long + "x"), 1));
        assert!(change.text.iter().all(|byte| *byte == 0));
        change.undo();
        assert_eq!(change.act(), Some(Act::Undo));
        change.length = 1;
        assert_eq!(change.act(), None);
        (change.kind, change.length) = (Act::INSERT, u32::MAX);
        assert_eq!(change.act(), None);
        change.kind = 3;
        assert_eq!(change.act(), None);
    }

    #[test]
    fn an_outcome_is_one_of_four() {
        for value in 0..6 {
            let known = Outcome::from_wire(value).map(|outcome| outcome as u64);
            assert_eq!(known, (1..5).contains(&value).then_some(value));
        }
    }
}
