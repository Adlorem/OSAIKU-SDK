//! A field for a password, with an eye in it that shows what has been typed.
//!
//! ```html
//! <div class="password-box" id="password-box" bind:selected="password-focused">
//!   <ui-text-input class="password-input" id="password" action="password" bind:text="password-mask"></ui-text-input>
//!   <ui-list-item class="password-eye" id="password-eye" action="password-eye">
//!     <ui-icon class="password-icon" id="password-icon" bind:text="password-icon"></ui-icon>
//!     <span class="action-name" id="password-eye-name" bind:text="password-eye-name"></span>
//!   </ui-list-item>
//! </div>
//! ```
//!
//! The application keeps a [`Password`] and hands it what is typed. The view
//! gets [`Password::mask`], one dot for each character, and [`Password::icon`].
//! Its word is the application's own, "Show password" or "Hide password".
//!
//! A shown password is never part of the view. Whoever reads a window, such as
//! the assistant, gets the dots. The application returns [`Password::revealed`]
//! with the field's id from `WindowApplication::private_text`, and only the
//! picture of that field has the characters. The icons go to
//! `WindowApplication::images`, behind those of the application
//! ([`image::join`](crate::image::join)).
//!
//! Styles of the application stand above these classes: a rule of it for every
//! `ui-text-input` changes this field too. Give the other fields a class.
use crate::MAX_LEAF_TEXT;
use core::fmt::{self, Write};

mod drawings;
/// The eye, open and crossed out.
pub use drawings::ICONS;

/// One hidden character.
const DOT: &str = "•";

/// A password of at most `N` bytes, erased when it is cleared or dropped.
pub struct Password<const N: usize> {
    bytes: [u8; N],
    length: usize,
    shown: bool,
}
impl<const N: usize> Password<N> {
    /// Every character is one dot in the view, which has to fit into one element.
    const FITS: () = assert!(N * DOT.len() <= MAX_LEAF_TEXT);
    pub const EMPTY: Self = {
        let () = Self::FITS;
        Self {
            bytes: [0; N],
            length: 0,
            shown: false,
        }
    };
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).unwrap_or("")
    }
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }
    /// Add a character at the end. False when it has no picture or no room.
    pub fn push(&mut self, character: char) -> bool {
        let end = self.length + character.len_utf8();
        if character.is_control() || end > N {
            return false;
        }
        character.encode_utf8(&mut self.bytes[self.length..end]);
        self.length = end;
        true
    }
    /// Erase the last character.
    pub fn pop(&mut self) {
        let start = self.as_str().char_indices().next_back();
        let start = start.map_or(0, |(at, _)| at);
        wipe(&mut self.bytes[start..self.length]);
        self.length = start;
    }
    /// Erase everything and hide what is typed from now on.
    pub fn clear(&mut self) {
        wipe(&mut self.bytes);
        self.length = 0;
        self.shown = false;
    }
    /// Whether the eye shows the password.
    pub fn shown(&self) -> bool {
        self.shown
    }
    /// The eye was pressed.
    pub fn toggle(&mut self) {
        self.shown = !self.shown;
    }
    /// What the field shows to everybody: a dot for each character.
    pub fn mask(&self, out: &mut impl Write) -> fmt::Result {
        self.as_str().chars().try_for_each(|_| out.write_str(DOT))
    }
    /// The name of the eye's icon: what a press will do.
    pub fn icon(&self) -> &'static str {
        if self.shown {
            "tint-password-hide"
        } else {
            "tint-password-show"
        }
    }
    /// The characters while the eye shows them, for the picture of the field.
    pub fn revealed(&self) -> Option<&str> {
        self.shown.then(|| self.as_str())
    }
}
impl<const N: usize> Drop for Password<N> {
    fn drop(&mut self) {
        self.clear();
    }
}
fn wipe(bytes: &mut [u8]) {
    bytes.fill(0);
    // Nobody reads these zeros, so the compiler could leave them out.
    core::hint::black_box(bytes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_model::Text;
    extern crate std;

    fn mask(password: &Password<8>) -> std::string::String {
        let mut text = Text::EMPTY;
        password.mask(&mut text).unwrap();
        text.as_str().into()
    }
    #[test]
    fn a_password_is_dots_until_the_eye_shows_it() {
        let mut password = Password::<8>::EMPTY;
        for c in "zażółć".chars() {
            let fits = password.as_str().len() + c.len_utf8() <= 8;
            assert_eq!(password.push(c), fits);
        }
        assert_eq!(password.as_str(), "zażół");
        assert!(!password.push('\n'));
        assert_eq!(mask(&password), "•••••");
        assert_eq!(password.revealed(), None);
        assert_eq!(password.icon(), "tint-password-show");
        password.toggle();
        assert_eq!(password.revealed(), Some("zażół"));
        assert_eq!(password.icon(), "tint-password-hide");
        password.pop();
        password.pop();
        assert_eq!(password.revealed(), Some("zaż"));
        assert_eq!(password.bytes[4..], [0; 4]);
        password.clear();
        assert!(password.is_empty() && !password.shown());
        assert_eq!(password.bytes, [0; 8]);
        password.pop();
        assert_eq!(mask(&password), "");
    }
    #[test]
    fn the_eye_has_both_its_icons_and_the_font_its_dot() {
        let mut password = Password::<8>::EMPTY;
        for _ in 0..2 {
            assert!(ICONS.iter().any(|set| set.name == password.icon()));
            password.toggle();
        }
        let dot = DOT.chars().next().map(u32::from).unwrap();
        assert!(crate::text_atlas::UI_TEXT_ATLAS_CODEPOINTS
            .binary_search(&dot)
            .is_ok());
    }
}
