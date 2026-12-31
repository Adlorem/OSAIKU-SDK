//! The bounded TOML subset used in the installed plain-text catalogs.
//! The caller owns the buffers and decides when a validated draft is published.
/// Bytes of one text. A leaf of a view holds half of it: only what a program puts
/// on several lines itself may be longer.
pub const MAX_LABEL: usize = 512;
/// Resource identifiers are ASCII. Translated labels are single-line, plain UTF-8.
pub fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}
pub fn label(value: &str) -> bool {
    value.len() <= MAX_LABEL && !value.is_empty() &&  !value.chars().any(|c| c.is_control() || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}
/// Read an unescaped TOML basic string. Reject unsupported escapes instead of changing their meaning.
pub fn string(input: &str) -> Option<&str> {
    let v = input.trim().strip_prefix('"')?.strip_suffix('"')?;
    (!v.contains(['"', '\\']) && label(v)).then_some(v)
}

/// A pattern may reference eight arguments by position. Moving an argument in a
/// translation is valid. Missing, added and unbalanced placeholders are refused.
pub fn parameters(mut text: &str) -> Option<[u8; 8]> {
    let mut seen = [0u8; 8];
    while let Some(at) = text.find(['{', '}']) {
        let bytes = text.as_bytes().get(at..at + 3)?;
        if bytes[0] != b'{' || bytes[2] != b'}' || !(b'0'..=b'7').contains(&bytes[1]) {
            return None;
        }
        let count = &mut seen[(bytes[1] - b'0') as usize];
        *count = count.checked_add(1)?;
        text = &text[at + 3..];
    }
    Some(seen)
}

pub fn render(
    mut pattern: &str,
    out: &mut impl core::fmt::Write,
    args: &[core::fmt::Arguments<'_>],
) -> core::fmt::Result {
    while let Some(at) = pattern.find('{') {
        out.write_str(&pattern[..at])?;
        let digits = pattern.as_bytes().get(at..at + 3).ok_or(core::fmt::Error)?;
        if digits[2] != b'}' {
            return Err(core::fmt::Error);
        }
        let index = digits[1].checked_sub(b'0').ok_or(core::fmt::Error)?;
        out.write_fmt(*args.get(usize::from(index)).ok_or(core::fmt::Error)?)?;
        pattern = &pattern[at + 3..];
    }
    out.write_str(pattern)
}
