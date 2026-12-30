//! The fonts of the computer, beside the one that the system draws its windows
//! with. An administrator adds and removes them in the settings of the system.
//! They are there for everybody, one file per style, in `/system/fonts`.
//!
//! A program needs no permission for them. Keep a [`Catalogue`] and call its
//! `refresh` now and then, for example when a list of fonts opens. [`load`] reads
//! the file of one entry into memory of the program, whose `memory_bytes` have to
//! allow for it; it waits for the disk, so call it from a worker. The crate
//! `osaiku-font` reads what comes back.
//!
//! In a document keep the family and the style, never an [`Entry::id`]: it holds
//! only until the font is removed or the computer starts again. A font that is not
//! there is no reason to refuse a document. Draw it with another one, and keep its
//! name for the day it comes back.
use crate::{abi::*, image_buffer::ImageBuffer, order};
use core::cmp::Ordering;

pub const SYSCALL: u64 = 441;
/// The largest file of one style.
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
/// So many styles can be there.
pub const MAX_FONTS: usize = 256;
/// The largest part of a file in one call.
pub const PIECE: usize = 64 * 1024;

/// In rdi. Changes need `permission::FONTS_WRITE` in the session of an
/// administrator; everything else is for every program.
pub mod op {
    /// A number that changes with the list, and `MANAGES` for a caller that may
    /// change it.
    pub const STATE: u64 = 1;
    /// The place in the list, a pointer to an `Entry` and its size. One, or zero
    /// behind the last. The list has no order.
    pub const LIST: u64 = 2;
    /// The `id` of an entry, the place in its file, a pointer and a length of at
    /// most `PIECE`. The number of bytes, zero at the end of the file.
    pub const READ: u64 = 3;
    /// A pointer to the `Entry` of a new font and its size. An addition of the same
    /// process that has not ended is dropped.
    pub const BEGIN: u64 = 4;
    /// The place in the new file, a pointer and a length of at most `PIECE`. The
    /// parts follow each other. With the last one the font is in the list.
    pub const WRITE: u64 = 5;
    /// The `id` of an entry.
    pub const REMOVE: u64 = 6;
    /// Drop what was begun.
    pub const CANCEL: u64 = 7;
}
pub const MANAGES: u64 = 1 << 62;

/// How a font describes its letters. It decides the ending of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    TrueType = 1,
    PostScript = 2,
}
impl Kind {
    /// From the first bytes of the file. A collection of several fonts is none.
    pub fn of(start: &[u8]) -> Option<Self> {
        match start.get(..4)? {
            b"\0\x01\0\0" | b"true" => Some(Self::TrueType),
            b"OTTO" => Some(Self::PostScript),
            _ => None,
        }
    }
    pub const fn ending(self) -> &'static str {
        match self {
            Self::TrueType => ".ttf",
            Self::PostScript => ".otf",
        }
    }
}

const FAMILY: usize = 64;
const STYLE: usize = 48;
/// Longest display name of a typeface, including the space before its variant.
pub const MAX_TYPEFACE_BYTES: usize = (FAMILY - 1) + 1 + (STYLE - 1);

/// One style of a family.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Zero for a font that is not in the list.
    pub id: u64,
    pub length: u64,
    kind: u64,
    family: [u8; FAMILY],
    style: [u8; STYLE],
}
impl Entry {
    pub const EMPTY: Self = Self {
        id: 0,
        length: 0,
        kind: 0,
        family: [0; FAMILY],
        style: [0; STYLE],
    };
    /// For a file with these names in it. What cannot stand in the name of a file
    /// is replaced, and a long name ends early. None without a family or with a
    /// file that is empty or too large.
    pub fn new(family: &str, style: &str, kind: Kind, length: usize) -> Option<Self> {
        let mut entry = Self {
            length: length as u64,
            kind: kind as u64,
            ..Self::EMPTY
        };
        tidy(family, &mut entry.family);
        tidy(style, &mut entry.style);
        if entry.style[0] == 0 {
            tidy("Regular", &mut entry.style);
        }
        entry.valid().then_some(entry)
    }
    /// Whether every part of it can stand in the list.
    pub fn valid(&self) -> bool {
        named(&self.family).is_some()
            && named(&self.style).is_some()
            && self.kind().is_some()
            && (1..=MAX_BYTES as u64).contains(&self.length)
    }
    pub fn kind(&self) -> Option<Kind> {
        [Kind::TrueType, Kind::PostScript]
            .into_iter()
            .find(|kind| *kind as u64 == self.kind)
    }
    /// Such as "Noto Serif".
    pub fn family(&self) -> &str {
        text(&self.family)
    }
    /// Such as "Bold Italic".
    pub fn style(&self) -> &str {
        text(&self.style)
    }
    /// Two files describe the same style, independently of their spelling in capitals.
    pub fn same_style(&self, other: &Self) -> bool {
        same(self.family(), other.family()) && same(self.style(), other.style())
    }
    /// From 100 to 900, as the name of the style says. 400 is regular, 700 bold.
    pub fn weight(&self) -> u16 {
        weight(self.style())
    }
    pub fn italic(&self) -> bool {
        let word = Style::new(self.style());
        word.says("italic") || word.says("oblique")
    }
    /// What a list of fonts calls it and the styles beside it: the family, with
    /// what the style adds to bold and italic. "Inter Light Italic" belongs to
    /// "Inter Light", which has no bold letters of its own.
    pub fn typeface(&self) -> Typeface<'_> {
        Typeface {
            family: self.family(),
            variant: split(self.style()).0,
        }
    }
    /// Whether the letters are the bold ones of the typeface.
    pub fn bold(&self) -> bool {
        split(self.style()).1
    }
    /// Families by name. Sort by the weight of the variant, so that its bold
    /// and slanted files always stay with it.
    pub fn order(&self, other: &Self) -> Ordering {
        compare(self.family(), other.family()).then_with(|| {
            let (a, bold_a) = split(self.style());
            let (b, bold_b) = split(other.style());
            let place = |variant: &str| (!variant.is_empty(), weight(variant));
            place(a)
                .cmp(&place(b))
                .then_with(|| compare(a, b))
                .then_with(|| bold_a.cmp(&bold_b))
                .then_with(|| self.italic().cmp(&other.italic()))
                .then_with(|| order::names(self.style(), other.style()))
                .then_with(|| self.family().cmp(other.family()))
        })
    }
    /// The bytes of the record.
    pub fn bytes(&self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        for (at, number) in [self.id, self.length, self.kind].into_iter().enumerate() {
            bytes[8 * at..8 * at + 8].copy_from_slice(&number.to_le_bytes());
        }
        bytes[24..24 + FAMILY].copy_from_slice(&self.family);
        bytes[24 + FAMILY..].copy_from_slice(&self.style);
        bytes
    }
    pub const BYTES: usize = 24 + FAMILY + STYLE;
    /// Whatever it says; ask `valid`.
    pub fn from_bytes(bytes: &[u8; Self::BYTES]) -> Self {
        let number = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        Self {
            id: number(0),
            length: number(8),
            kind: number(16),
            family: bytes[24..24 + FAMILY].try_into().unwrap(),
            style: bytes[24 + FAMILY..].try_into().unwrap(),
        }
    }
}
const _: () = assert!(core::mem::size_of::<Entry>() == Entry::BYTES);

/// Lowercase ASCII letters of the style, once for all the words being looked up.
struct Style {
    letters: [u8; STYLE],
    length: usize,
}
impl Style {
    fn new(style: &str) -> Self {
        let mut letters = [0; STYLE];
        let mut length = 0;
        for byte in style.bytes().filter(u8::is_ascii_alphabetic).take(STYLE) {
            letters[length] = byte.to_ascii_lowercase();
            length += 1;
        }
        Self { letters, length }
    }
    fn says(&self, word: &str) -> bool {
        self.letters[..self.length]
            .windows(word.len())
            .any(|part| part == word.as_bytes())
    }
}
fn weight(style: &str) -> u16 {
    if style.is_empty() {
        return 400;
    }
    let style = Style::new(style);
    // The longer words come before those that they contain.
    const WORDS: [(&str, u16); 16] = [
        ("extralight", 200),
        ("ultralight", 200),
        ("semilight", 300),
        ("light", 300),
        ("thin", 100),
        ("hairline", 100),
        ("semibold", 600),
        ("demibold", 600),
        ("demi", 600),
        ("extrabold", 800),
        ("ultrabold", 800),
        ("extrablack", 900),
        ("bold", 700),
        ("black", 900),
        ("heavy", 900),
        ("medium", 500),
    ];
    let word = WORDS.iter().find(|(word, _)| style.says(word));
    word.map_or(400, |(_, weight)| *weight)
}

/// Up to four styles that a program tells apart by its buttons for bold and
/// italic letters. As text it is the name for a list.
#[derive(Clone, Copy, Debug)]
pub struct Typeface<'a> {
    pub family: &'a str,
    /// Such as "Light" or "Condensed", mostly nothing.
    pub variant: &'a str,
}
impl PartialEq for Typeface<'_> {
    fn eq(&self, other: &Self) -> bool {
        same(self.family, other.family) && same(self.variant, other.variant)
    }
}
impl Typeface<'_> {
    /// Whether this is its name, as text. Capitals do not matter, as in documents
    /// that come from elsewhere.
    pub fn is_called(&self, name: &str) -> bool {
        if self.variant.is_empty() {
            return same(self.family, name);
        }
        if self.family.is_ascii() && name.is_ascii() {
            return name
                .get(..self.family.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(self.family))
                && name[self.family.len()..]
                    .strip_prefix(' ')
                    .is_some_and(|s| same(self.variant, s));
        }
        let own = [self.family, " ", self.variant];
        own.into_iter().flat_map(small).eq(small(name))
    }
}
fn small(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().flat_map(char::to_lowercase)
}
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || (!(a.is_ascii() && b.is_ascii()) && small(a).eq(small(b)))
}
fn compare(a: &str, b: &str) -> Ordering {
    if same(a, b) {
        return Ordering::Equal;
    }
    // Keep the entire lowercase spelling when one letter becomes several
    // (for example İ becomes i followed by a combining dot).
    fn folded<'a>(name: &'a str, out: &'a mut [u8; FAMILY * 3]) -> &'a str {
        if name.is_ascii() {
            return name;
        }
        let mut end = 0;
        for letter in small(name) {
            if end + letter.len_utf8() > out.len() {
                // Only an external lookup can exceed the space for a catalogue name.
                return name;
            }
            end += letter.encode_utf8(&mut out[end..]).len();
        }
        core::str::from_utf8(&out[..end]).unwrap()
    }
    let order = if a.is_ascii() && b.is_ascii() {
        order::natural(a, b)
    } else {
        order::natural(
            folded(a, &mut [0; FAMILY * 3]),
            folded(b, &mut [0; FAMILY * 3]),
        )
    };
    order.then_with(|| small(a).cmp(small(b)))
}
impl core::fmt::Display for Typeface<'_> {
    fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        out.write_str(self.family)?;
        if self.variant.is_empty() {
            return Ok(());
        }
        write!(out, " {}", self.variant)
    }
}
/// The style without the words for bold and italic, and whether it is bold.
fn split(style: &str) -> (&str, bool) {
    const PLAIN: [&str; 6] = ["regular", "normal", "roman", "book", "italic", "oblique"];
    let is = |word: &str, other: &str| word.eq_ignore_ascii_case(other);
    let mut bold = false;
    let mut drops = |word: &str| {
        bold |= is(word, "bold");
        is(word, "bold") || PLAIN.iter().any(|plain| is(word, plain))
    };
    let mut rest = style.trim();
    // Some write "BoldItalic".
    for slant in ["italic", "oblique"] {
        let at = rest.len().saturating_sub(slant.len());
        if rest.is_char_boundary(at) && is(&rest[at..], slant) {
            rest = rest[..at].trim_end_matches([' ', '-']);
        }
    }
    loop {
        let first = rest.split(' ').next().unwrap_or("");
        let last = rest.rsplit(' ').next().unwrap_or("");
        rest = if rest.is_empty() {
            return (rest, bold);
        } else if drops(first) {
            rest[first.len()..].trim_start()
        } else if drops(last) {
            rest[..rest.len() - last.len()].trim_end()
        } else {
            return (rest, bold);
        };
    }
}

/// Accessing a name does not repeat the admission checks on every comparison.
fn text(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(0);
    core::str::from_utf8(&bytes[..end]).unwrap_or("")
}
/// A name that can also be the name of a file: UTF-8, then zeros.
fn named(bytes: &[u8]) -> Option<&str> {
    let end = bytes.iter().position(|b| *b == 0)?;
    let name = core::str::from_utf8(&bytes[..end]).ok()?;
    let plain = !name.is_empty()
        && !name.starts_with(['.', '@'])
        && name.trim() == name
        && !name.contains(refused)
        && bytes[end..].iter().all(|b| *b == 0);
    plain.then_some(name)
}
fn refused(c: char) -> bool {
    c.is_control() || matches!(c, '/' | '\\' | ':' | '\u{2028}' | '\u{2029}')
}
/// `out` has room for a zero at the end.
fn tidy(name: &str, out: &mut [u8]) {
    out.fill(0);
    let mut length = 0;
    let name = name.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '@'));
    for c in name.chars() {
        let c = if refused(c) { '-' } else { c };
        if length + c.len_utf8() >= out.len() {
            break;
        }
        length += c.encode_utf8(&mut out[length..]).len();
    }
    let kept = core::str::from_utf8(&out[..length]).map_or(0, |name| name.trim_end().len());
    out[kept..].fill(0);
}

/// One call with what it lends to the system.
pub enum Request<'a> {
    State,
    List(u64, &'a mut Entry),
    Read(u64, u64, &'a mut [u8]),
    Begin(&'a Entry),
    Write(u64, &'a [u8]),
    Remove(u64),
    Cancel,
}

/// The list as a program keeps it, sorted by [`Entry::order`]. Its memory comes
/// with the first font.
pub struct Catalogue {
    memory: Option<ImageBuffer>,
    count: usize,
    state: u64,
}
impl Default for Catalogue {
    fn default() -> Self {
        Self::EMPTY
    }
}
impl Catalogue {
    pub const EMPTY: Self = Self {
        memory: None,
        count: 0,
        state: 0,
    };
    /// True when a complete new list has replaced the old one. On a read or
    /// allocation failure the old snapshot stays in place until the next try.
    pub fn refresh(&mut self) -> bool {
        self.refresh_with(ask)
    }
    fn refresh_with(&mut self, mut ask: impl FnMut(Request<'_>) -> Result<u64, isize>) -> bool {
        // An administrator may change the list while it is being read.
        for _ in 0..4 {
            let Ok(state) = ask(Request::State) else {
                return false;
            };
            if state == self.state {
                return false;
            }
            // A failed read or a moving list must not publish half a catalogue.
            let mut next = Self::EMPTY;
            loop {
                let mut entry = Entry::EMPTY;
                match ask(Request::List(next.count as u64, &mut entry)) {
                    Ok(0) => break,
                    Ok(1) if next.insert(entry) => {}
                    _ => return false,
                }
            }
            if ask(Request::State) == Ok(state) {
                next.state = state;
                *self = next;
                return true;
            }
        }
        false
    }
    fn insert(&mut self, entry: Entry) -> bool {
        if self.count == MAX_FONTS || !entry.valid() {
            return false;
        }
        if self.memory.is_none() {
            self.memory = ImageBuffer::new(MAX_FONTS * Entry::BYTES);
        }
        let at = self
            .entries()
            .partition_point(|e| e.order(&entry) == Ordering::Less);
        let Some(memory) = &mut self.memory else {
            return false;
        };
        let (from, end) = (at * Entry::BYTES, self.count * Entry::BYTES);
        let bytes = memory.bytes_mut();
        bytes.copy_within(from..end, from + Entry::BYTES);
        bytes[from..from + Entry::BYTES].copy_from_slice(&entry.bytes());
        self.count += 1;
        true
    }
    /// Whether this program may change the list for the person at the computer.
    pub fn manages(&self) -> bool {
        self.state & MANAGES != 0
    }
    pub fn entries(&self) -> &[Entry] {
        let Some(memory) = &self.memory else {
            return &[];
        };
        // SAFETY: the buffer is aligned for u64, holds `count` whole records, and
        // all bytes are a record.
        unsafe { core::slice::from_raw_parts(memory.bytes().as_ptr().cast(), self.count) }
    }
    /// The styles of one family.
    pub fn family(&self, family: &str) -> &[Entry] {
        let entries = self.entries();
        let first = entries.partition_point(|e| compare(e.family(), family).is_lt());
        let rest = &entries[first..];
        let count = rest.iter().take_while(|e| same(e.family(), family)).count();
        &rest[..count]
    }
    /// One style by its names.
    pub fn find(&self, family: &str, style: &str) -> Option<&Entry> {
        self.family(family).iter().find(|e| same(e.style(), style))
    }
    /// One entry of every typeface, for a list to choose from. Its name is
    /// [`Entry::typeface`].
    pub fn typefaces(&self) -> impl Iterator<Item = &Entry> {
        // The styles of a typeface stand beside each other.
        let mut last = None;
        self.entries().iter().filter(move |entry| {
            let face = entry.typeface();
            last.replace(face) != Some(face)
        })
    }
    /// The style of a typeface for these letters. Without one of its own it is the
    /// nearest, see [`nearest`].
    pub fn face(&self, typeface: &str, bold: bool, italic: bool) -> Option<&Entry> {
        nearest(self.entries(), typeface, bold, italic)
    }
    /// The style of a family that is closest to a weight, slanted or not. The
    /// program makes the letters thicker or slants them if that is not enough.
    pub fn closest(&self, family: &str, weight: u16, italic: bool) -> Option<&Entry> {
        self.family(family)
            .iter()
            .min_by_key(|e| (e.italic() != italic, e.weight().abs_diff(weight)))
    }
}

/// The entry of a typeface for bold or italic letters, else the nearest. The
/// program makes letters bold where `bold` is false and slants them where
/// `italic` is false.
pub fn nearest<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
    typeface: &str,
    bold: bool,
    italic: bool,
) -> Option<&'a Entry> {
    let ascii = typeface.is_ascii();
    let mut best = None;
    for entry in entries {
        let family = entry.family();
        // Avoid parsing the style of every unrelated family in a document.
        if ascii
            && family.is_ascii()
            && !typeface
                .get(..family.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(family))
        {
            continue;
        }
        let (variant, thick) = split(entry.style());
        if !(Typeface { family, variant }).is_called(typeface) {
            continue;
        }
        let distance = (entry.italic() != italic, thick != bold);
        if distance == (false, false) {
            return Some(entry);
        }
        if best.is_none_or(|(old, _)| distance < old) {
            best = Some((distance, entry));
        }
    }
    best.map(|(_, entry)| entry)
}

/// A part of the file of an entry, from the place `at` on: how many bytes there were
/// for `out`, of which at most [`PIECE`] are filled, and zero behind the end. For a
/// program that needs only some tables. It waits for the disk like [`load`].
pub fn read(id: u64, at: u64, out: &mut [u8]) -> Result<usize, isize> {
    let room = out.len().min(PIECE);
    let read = patiently(|| ask(Request::Read(id, at, &mut out[..room])), &mut pause)?;
    let read = usize::try_from(read).unwrap_or(usize::MAX);
    if read > room {
        return Err(SYSCALL_ERR_INVALID_STATE);
    }
    Ok(read)
}
/// The whole file of an entry. It waits for the disk: call it from a worker.
/// `SYSCALL_ERR_NOT_FOUND` says that the font has been removed.
pub fn load(entry: &Entry) -> Result<ImageBuffer, isize> {
    load_with(entry, ask, pause)
}
fn load_with(
    entry: &Entry,
    mut ask: impl FnMut(Request<'_>) -> Result<u64, isize>,
    mut pause: impl FnMut(u64),
) -> Result<ImageBuffer, isize> {
    let length = usize::try_from(entry.length).unwrap_or(usize::MAX);
    if !(1..=MAX_BYTES).contains(&length) {
        return Err(SYSCALL_ERR_INVALID_BUFFER);
    }
    let mut file = ImageBuffer::new(length).ok_or(SYSCALL_ERR_LIMIT_EXCEEDED)?;
    let mut at = 0;
    while at < length {
        let end = length.min(at + PIECE);
        let part = &mut file.bytes_mut()[at..end];
        let read = patiently(|| ask(Request::Read(entry.id, at as u64, part)), &mut pause)?;
        match usize::try_from(read) {
            Ok(read) if (1..=end - at).contains(&read) => at += read,
            _ => return Err(SYSCALL_ERR_INVALID_STATE),
        }
    }
    Ok(file)
}
/// Add a font for everybody. `progress` hears how many bytes are kept and says
/// whether to go on. It waits for the disk: call it from a worker.
///
/// The system answers `SYSCALL_ERR_PERMISSION_DENIED` without an administrator,
/// `SYSCALL_ERR_INVALID_TARGET` when this style of the family is there already and
/// `SYSCALL_ERR_LIMIT_EXCEEDED` when there is no room for another font.
pub fn add(
    entry: &Entry,
    file: &[u8],
    mut progress: impl FnMut(usize) -> bool,
) -> Result<(), isize> {
    add_with(entry, file, ask, pause, &mut progress)
}
fn add_with(
    entry: &Entry,
    file: &[u8],
    mut ask: impl FnMut(Request<'_>) -> Result<u64, isize>,
    mut pause: impl FnMut(u64),
    progress: &mut dyn FnMut(usize) -> bool,
) -> Result<(), isize> {
    if entry.length != file.len() as u64 || !entry.valid() {
        return Err(SYSCALL_ERR_INVALID_BUFFER);
    }
    patiently(|| ask(Request::Begin(entry)), &mut pause)?;
    let mut at = 0;
    for part in file.chunks(PIECE) {
        let kept = if progress(at) {
            patiently(|| ask(Request::Write(at as u64, part)), &mut pause)
        } else {
            Err(SYSCALL_ERR_TIMEOUT)
        };
        if let Err(error) = kept {
            let _ = ask(Request::Cancel);
            return Err(error);
        }
        at += part.len();
    }
    Ok(())
}
/// Take a font away from everybody. A program that has it open keeps it until it
/// ends. It waits for the disk: call it from a worker.
pub fn remove(id: u64) -> Result<(), isize> {
    patiently(|| ask(Request::Remove(id)), &mut pause).map(|_| ())
}

/// Somebody else may use the disk at the moment.
fn patiently(
    mut call: impl FnMut() -> Result<u64, isize>,
    pause: &mut impl FnMut(u64),
) -> Result<u64, isize> {
    let (mut waited, mut step) = (0, 1_000);
    loop {
        match call() {
            Err(SYSCALL_ERR_BUSY) if waited < crate::private_data::PATIENCE => {
                pause(step);
                waited += step;
                step = (2 * step).min(64_000);
            }
            answer => return answer,
        }
    }
}
fn pause(_us: u64) {
    #[cfg(all(target_os = "none", target_arch = "x86_64"))]
    crate::desktop::thread_sleep(_us);
}

#[cfg(all(target_os = "none", target_arch = "x86_64"))]
pub fn ask(request: Request<'_>) -> Result<u64, isize> {
    let mut record = [0; Entry::BYTES];
    let size = Entry::BYTES as u64;
    let mut listed = None;
    let arguments = match request {
        Request::State => [op::STATE, 0, 0, 0, 0],
        Request::List(place, entry) => {
            listed = Some(entry);
            [op::LIST, place, record.as_mut_ptr() as u64, size, 0]
        }
        Request::Read(id, at, out) => {
            let length = out.len() as u64;
            [op::READ, id, at, out.as_mut_ptr() as u64, length]
        }
        Request::Begin(entry) => {
            record = entry.bytes();
            [op::BEGIN, record.as_ptr() as u64, size, 0, 0]
        }
        Request::Write(at, bytes) => {
            let length = bytes.len() as u64;
            [op::WRITE, at, bytes.as_ptr() as u64, length, 0]
        }
        Request::Remove(id) => [op::REMOVE, id, 0, 0, 0],
        Request::Cancel => [op::CANCEL, 0, 0, 0, 0],
    };
    // SAFETY: the system reads or writes only the lent bytes, during the call.
    let answer = unsafe { crate::raw::syscall(SYSCALL, arguments) };
    if (answer as isize) < 0 {
        return Err(answer as isize);
    }
    if let Some(entry) = listed {
        *entry = Entry::from_bytes(&record);
    }
    Ok(answer)
}
/// The boot programs share this crate and know no fonts.
#[cfg(target_os = "uefi")]
pub fn ask(_: Request<'_>) -> Result<u64, isize> {
    Err(SYSCALL_ERR_NOT_SUPPORTED)
}
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub fn ask(request: Request<'_>) -> Result<u64, isize> {
    crate::host::system()?.fonts(request)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{vec, vec::Vec};

    fn entry(family: &str, style: &str) -> Entry {
        Entry::new(family, style, Kind::TrueType, 10).unwrap()
    }
    #[test]
    fn names_become_names_of_files() {
        let e = Entry::new(" ../A/B:C\n", "", Kind::PostScript, 7).unwrap();
        assert_eq!((e.family(), e.style()), ("-A-B-C-", "Regular"));
        assert_eq!((e.kind(), e.length), (Some(Kind::PostScript), 7));
        assert_eq!(Entry::from_bytes(&e.bytes()), e);
        let long = entry(&"ż".repeat(90), &"x".repeat(90));
        assert_eq!((long.family().len(), long.style().len()), (62, 47));
        for (family, length) in [("", 1), (" . ", 1), ("A", 0), ("A", MAX_BYTES + 1)] {
            assert!(Entry::new(family, "Bold", Kind::TrueType, length).is_none());
        }
        // The system asks this about a record that anybody may have made.
        for bad in ["a/b", ".a", "a ", "", "a\0b", "@a"] {
            let mut e = entry("A", "B");
            e.family.fill(0);
            e.family[..bad.len()].copy_from_slice(bad.as_bytes());
            assert!(!e.valid(), "{bad:?}");
        }
        let mut e = entry("A", "B");
        e.family = [b'a'; FAMILY];
        assert!(!e.valid());
        assert_eq!(Kind::of(b"OTTO"), Some(Kind::PostScript));
        assert_eq!(Kind::of(b"\0\x01\0\0\0"), Some(Kind::TrueType));
        assert!(Kind::of(b"ttcf").is_none() && Kind::of(b"OT").is_none());
    }
    #[test]
    fn a_style_tells_its_weight() {
        for (style, weight, italic) in [
            ("Regular", 400, false),
            ("Book Oblique", 400, true),
            ("Semi-Bold Italic", 600, true),
            ("ExtraBold", 800, false),
            ("Extra Light", 200, false),
            ("BOLD", 700, false),
            ("Medium", 500, false),
            ("Black", 900, false),
        ] {
            let e = entry("A", style);
            assert_eq!((e.weight(), e.italic()), (weight, italic), "{style}");
        }
    }

    #[test]
    fn styles_with_buttons_of_their_own_share_a_typeface() {
        for (style, name, bold, italic) in [
            ("Regular", "Ala", false, false),
            ("Book Oblique", "Ala", false, true),
            ("Bold Italic", "Ala", true, true),
            ("BoldItalic", "Ala", true, true),
            ("BOLD", "Ala", true, false),
            ("Light Italic", "Ala Light", false, true),
            ("LightItalic", "Ala Light", false, true),
            ("Bold Condensed Italic", "Ala Condensed", true, true),
            ("SemiBold", "Ala SemiBold", false, false),
            ("Żółty", "Ala Żółty", false, false),
        ] {
            let e = entry("Ala", style);
            assert_eq!(std::format!("{}", e.typeface()), name, "{style}");
            assert_eq!((e.bold(), e.italic()), (bold, italic), "{style}");
            assert!(e.typeface().is_called(name));
            assert!(e.typeface().is_called(&name.to_uppercase()));
            for other in ["Al", "Ala 2", "Ala ", "AlaLight", ""] {
                assert!(!e.typeface().is_called(other), "{style} {other}");
            }
        }
        let fonts = ["Bold", "Regular", "Light", "Italic"].map(|style| entry("Ala", style));
        let style = |bold, italic| nearest(&fonts, "Ala", bold, italic).unwrap().style();
        assert_eq!(
            (style(false, false), style(true, false)),
            ("Regular", "Bold")
        );
        // Slanted letters can be made bold better than the other way round.
        assert_eq!(
            (style(false, true), style(true, true)),
            ("Italic", "Italic")
        );
        assert_eq!(
            nearest(&fonts, "Ala light", true, true).unwrap().style(),
            "Light"
        );
        assert!(nearest(&fonts, "Ola", false, false).is_none());
    }

    #[test]
    fn case_and_bold_variants_do_not_split_a_family() {
        let mut list = Catalogue::EMPTY;
        for (family, style) in [
            ("Łódź", "Light Bold"),
            ("ŁÓDŹ", "Regular"),
            ("łódź", "Medium"),
            ("Łódź", "Light"),
            ("ŁÓDŹ", "Bold"),
        ] {
            assert!(list.insert(entry(family, style)));
        }
        assert_eq!(list.family("łÓDŹ").len(), 5);
        assert_eq!(list.typefaces().count(), 3);
        let light = list.face("ŁÓDŹ light", true, false).unwrap();
        assert_eq!(light.style(), "Light Bold");
        assert!(light.same_style(&entry("łódź", "LIGHT bold")));
        assert_eq!(list.find("łódź", "BOLD").unwrap().style(), "Bold");
        for (family, style) in [("İ", "Regular"), ("iZ", "Regular"), ("i\u{307}", "Bold")] {
            assert!(list.insert(entry(family, style)));
        }
        assert_eq!(list.family("İ").len(), 2);
    }

    #[test]
    fn only_a_complete_snapshot_replaces_a_catalogue() {
        let mut list = Catalogue::EMPTY;
        assert!(list.insert(entry("Old", "Regular")));
        let mut revision = 1;
        for failure in [true, false] {
            let changed = list.refresh_with(|request| match request {
                Request::State => {
                    revision += 1;
                    Ok(revision)
                }
                Request::List(0, out) => {
                    *out = entry("New", "Regular");
                    Ok(1)
                }
                Request::List(..) if failure => Err(SYSCALL_ERR_BUSY),
                Request::List(..) => Ok(0),
                _ => panic!(),
            });
            assert!(!changed);
            assert_eq!(list.entries(), &[entry("Old", "Regular")]);
        }
    }

    /// A list that changes once while it is being read.
    #[test]
    fn a_catalogue_is_sorted_and_whole() {
        let mut fonts: Vec<Entry> = [
            ("Zebra", "Regular"),
            ("Ala", "Bold Italic"),
            ("Ala", "Bold"),
            ("ala 10", "Regular"),
            ("Ala", "Italic"),
            ("Ala 2", "Regular"),
            ("Ala", "Light"),
        ]
        .map(|(family, style)| entry(family, style))
        .into();
        let (mut state, mut calls) = (5, 0);
        let mut ask = |request: Request<'_>| {
            calls += 1;
            if calls == 4 {
                fonts.push(entry("Ala", "Regular"));
                state += 1;
            }
            match request {
                Request::State => Ok(state | MANAGES),
                Request::List(at, out) => Ok(fonts.get(at as usize).map_or(0, |e| {
                    *out = *e;
                    1
                })),
                _ => panic!(),
            }
        };
        let mut list = Catalogue::EMPTY;
        assert!(list.entries().is_empty() && list.closest("Ala", 400, false).is_none());
        assert!(list.refresh_with(&mut ask));
        assert!(!list.refresh_with(&mut ask) && list.manages());
        let names = list.entries().iter().map(|e| (e.family(), e.style()));
        assert_eq!(
            names.collect::<Vec<_>>(),
            [
                ("Ala", "Regular"),
                ("Ala", "Italic"),
                ("Ala", "Bold"),
                ("Ala", "Bold Italic"),
                ("Ala", "Light"),
                ("Ala 2", "Regular"),
                ("ala 10", "Regular"),
                ("Zebra", "Regular"),
            ]
        );
        assert_eq!(list.family("Ala").len(), 5);
        let names = list.typefaces().map(|e| std::format!("{}", e.typeface()));
        assert_eq!(
            names.collect::<Vec<_>>(),
            ["Ala", "Ala Light", "Ala 2", "ala 10", "Zebra"]
        );
        assert_eq!(list.face("Ala", true, true).unwrap().style(), "Bold Italic");
        assert!(list.find("Ala", "Bold").is_some() && list.find("Zebra", "Bold").is_none());
        let closest = |weight, italic| list.closest("Ala", weight, italic).unwrap().style();
        assert_eq!(closest(900, false), "Bold");
        assert_eq!(closest(500, true), "Italic");
        assert_eq!(list.closest("Zebra", 700, true).unwrap().style(), "Regular");
    }

    #[test]
    fn files_go_in_parts_and_wait_for_the_disk() {
        let file: Vec<u8> = (0..PIECE * 2 + 9).map(|i| (i % 251) as u8).collect();
        let e = Entry::new("A", "B", Kind::TrueType, file.len()).unwrap();
        let (mut kept, mut busy, mut waited) = (Vec::new(), 0, 0);
        let mut ask = |request: Request<'_>| {
            busy += 1;
            if busy % 3 == 0 {
                return Err(SYSCALL_ERR_BUSY);
            }
            match request {
                Request::Begin(new) => assert_eq!(*new, e),
                Request::Write(at, part) => {
                    assert_eq!(at, kept.len() as u64);
                    kept.extend_from_slice(part);
                }
                Request::Read(_, at, out) => {
                    let part = &kept[at as usize..][..out.len()];
                    out.copy_from_slice(part);
                    return Ok(out.len() as u64);
                }
                _ => panic!(),
            }
            Ok(0)
        };
        let mut seen = vec![];
        let mut progress = |at| {
            seen.push(at);
            true
        };
        add_with(&e, &file, &mut ask, |us| waited += us, &mut progress).unwrap();
        assert_eq!(seen, [0, PIECE, 2 * PIECE]);
        let read = load_with(&e, &mut ask, |us| waited += us).unwrap();
        assert!(read.bytes() == file && waited > 0);
        // A person who has enough, and a disk that never answers.
        let mut dropped = false;
        let mut stop = |request: Request<'_>| {
            dropped |= matches!(request, Request::Cancel);
            Ok(0)
        };
        let stopped = add_with(&e, &file, &mut stop, |_| (), &mut |at| at == 0);
        assert!(stopped == Err(SYSCALL_ERR_TIMEOUT) && dropped);
        let never = |_: Request<'_>| Err(SYSCALL_ERR_BUSY);
        assert_eq!(load_with(&e, never, |_| ()).err(), Some(SYSCALL_ERR_BUSY));
        assert!(load_with(&e, |_| Ok(0), |_| ()).is_err());
    }
}
