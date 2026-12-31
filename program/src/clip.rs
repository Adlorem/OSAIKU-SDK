//! What one copy holds, and what a paste gets: a text, the same with its look, and a
//! picture. A program that only knows text needs `osaiku_runtime::clipboard` alone.
//!
//! What comes in was made by another program, or by a page that was open in one: read
//! HTML and pictures like a file from a stranger.
use alloc::{string::String, vec::Vec};
use osaiku_runtime::{
    abi::{SYSCALL_ERR_INVALID_STATE, SYSCALL_ERR_LIMIT_EXCEEDED},
    clipboard::{write_forms, Form, Paste},
};

/// An empty form is one that is not there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clip {
    pub text: String,
    /// A piece of HTML, see [`Form::Html`].
    pub html: String,
    /// A PNG file.
    pub picture: Vec<u8>,
}
impl Clip {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.html.is_empty() && self.picture.is_empty()
    }
    /// The answer to a paste, once for each press, with the forms that the program can
    /// use. One that cannot be read is left out, unless it is the only one.
    pub fn paste(wanted: &[Form]) -> Result<Self, isize> {
        let paste = Paste::begin()?;
        let (mut clip, mut failed) = (Self::default(), None);
        for form in wanted {
            match read(&paste, *form) {
                Ok(bytes) if *form == Form::Picture => clip.picture = bytes,
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) if *form == Form::Text => clip.text = text,
                    Ok(html) => clip.html = html,
                    Err(_) => failed = Some(SYSCALL_ERR_INVALID_STATE),
                },
                Err(error) => failed = Some(error),
            }
        }
        match failed {
            Some(error) if clip.is_empty() => Err(error),
            _ => Ok(clip),
        }
    }
    /// The answer to a copy or a cut, once. The look or the picture is left out when it is
    /// too long; without all of the text nothing changes.
    pub fn copy(&self) -> Result<(), isize> {
        let all = [
            (Form::Text, self.text.as_bytes()),
            (Form::Html, self.html.as_bytes()),
            (Form::Picture, &self.picture[..]),
        ];
        if self.text.len() > Form::Text.limit() {
            return Err(SYSCALL_ERR_LIMIT_EXCEEDED);
        }
        let fits = |(form, bytes): &(Form, &[u8])| (1..=form.limit()).contains(&bytes.len());
        let forms: Vec<_> = all.into_iter().filter(fits).collect();
        write_forms(&forms)
    }
}
fn read(paste: &Paste, form: Form) -> Result<Vec<u8>, isize> {
    let length = paste.length(form)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| SYSCALL_ERR_LIMIT_EXCEEDED)?;
    bytes.resize(length, 0);
    let total = paste.read(form, &mut bytes)?;
    (total == length)
        .then_some(bytes)
        .ok_or(SYSCALL_ERR_INVALID_STATE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const ALL: &[Form] = &Form::ALL;

    #[test]
    fn a_copy_comes_back_in_the_forms_that_a_program_wants() {
        let clip = Clip {
            text: "żuk".into(),
            html: "<b>żuk</b>".into(),
            picture: vec![7; 3 << 20],
        };
        clip.copy().unwrap();
        assert_eq!(Clip::paste(ALL), Ok(clip));
        let text = Clip::paste(&[Form::Text]).unwrap();
        assert_eq!(text, Clip::text("żuk"));
        // The next copy has nothing of this one.
        Clip::text("a").copy().unwrap();
        assert_eq!(Clip::paste(ALL), Ok(Clip::text("a")));
    }
    #[test]
    fn what_is_too_long_is_left_out_but_never_a_part_of_the_text() {
        let long = "a".repeat(Form::Html.limit() + 1);
        let clip = Clip {
            text: "a".into(),
            html: long.clone(),
            picture: Vec::new(),
        };
        clip.copy().unwrap();
        assert_eq!(Clip::paste(ALL), Ok(Clip::text("a")));
        assert!(Clip::text(long).copy().is_err() && Clip::default().copy().is_err());
        assert_eq!(Clip::paste(ALL), Ok(Clip::text("a")));
        // Bytes that are no text make the rest no worse.
        write_forms(&[(Form::Text, b"b"), (Form::Html, b"\xff")]).unwrap();
        assert_eq!(Clip::paste(ALL), Ok(Clip::text("b")));
        assert!(Clip::paste(&[Form::Html]).is_err());
    }
}
