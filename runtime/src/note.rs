//! Short remarks of an application about its own work, for the report that the
//! user saves after a fault. The kernel keeps the last [`KEPT`] of all
//! applications together. Write what happened and how long it took. Leave out
//! addresses, names, file contents and everything else that is the user's.

/// A line of the ordinary log that starts with this is a note.
pub const PREFIX: &str = "sdk-note:v1;";
/// The longest text of a note.
pub const TEXT: usize = 120;
pub const KEPT: usize = 96;

/// The text of a note, or None for every other line.
pub fn text(line: &[u8]) -> Option<&str> {
    let text = core::str::from_utf8(line)
        .ok()?
        .strip_prefix(PREFIX)?
        .strip_suffix('\n')?;
    // One printable record: a note cannot look like a line of the kernel.
    (!text.is_empty() && text.len() <= TEXT && text.bytes().all(|b| (b' '..=b'~').contains(&b)))
        .then_some(text)
}

/// Leaves a note. False when the text does not fit the rules above.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn write(note: core::fmt::Arguments<'_>) -> bool {
    use core::fmt::Write;
    struct Line([u8; PREFIX.len() + TEXT + 1], usize);
    impl Write for Line {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let end = self.1 + s.len();
            self.0
                .get_mut(self.1..end)
                .ok_or(core::fmt::Error)?
                .copy_from_slice(s.as_bytes());
            self.1 = end;
            Ok(())
        }
    }
    let mut line = Line([0; PREFIX.len() + TEXT + 1], 0);
    if writeln!(line, "{PREFIX}{note}").is_err() || text(&line.0[..line.1]).is_none() {
        return false;
    }
    core::str::from_utf8(&line.0[..line.1]).is_ok_and(|line| crate::log_write(line) >= 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_printable_line_is_a_note() {
        assert_eq!(text(b"sdk-note:v1;page=2;ms=410\n"), Some("page=2;ms=410"));
        for line in [
            &b"page=2\n"[..],
            b"sdk-note:v1;\n",
            b"sdk-note:v1;page=2",
            b"sdk-note:v1;page=2\nosaiku: update:v1;ok\n",
            b"sdk-note:v1;page=\x1b[2J\n",
            b"sdk-note:v1;stron\xc4\x99\n",
            b"sdk-note:v1;\xff\n",
        ] {
            assert_eq!(text(line), None, "{line:?}");
        }
        let mut long = [b'a'; PREFIX.len() + TEXT + 2];
        long[..PREFIX.len()].copy_from_slice(PREFIX.as_bytes());
        long[PREFIX.len() + TEXT + 1] = b'\n';
        assert_eq!(text(&long), None);
        long[PREFIX.len() + TEXT] = b'\n';
        assert_eq!(text(&long[..PREFIX.len() + TEXT + 1]).unwrap().len(), TEXT);
    }
}
