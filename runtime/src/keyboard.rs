//! Keyboard layouts: what the keys of every keyboard type.
//!
//! A layout is a small file. The kernel knows only how to read one, and has the
//! US layout for the case that there is no other. The input service brings the
//! layouts of the system as one `Library`; an administrator can install more from
//! files, for everybody who uses the computer. A person's settings hold only the
//! code of the layout they chose. Shortcuts with the Windows key stay on the same
//! keys in every layout.
//!
//! The file, little-endian, without anything after its end:
//!
//! | at  | bytes | |
//! |-----|-------|-|
//! | 0   | 8     | `OSKB0001` |
//! | 8   | 24    | code: lowercase ASCII letters, digits and `-`, then zeros |
//! | 32  | 48    | English name, UTF-8, then zeros |
//! | 80  | 48    | Polish name |
//! | 128 | 1     | `ALTGR`, `LATIN`, `LATIN_ALTGR` |
//! | 129 | 1     | dead states |
//! | 130 | 2     | steps |
//! | 132 | 4     | zeros |
//! | 136 | 464   | the page of the layout |
//! |     | 464   | with `LATIN`: the page that types Latin letters |
//! |     | 2 each | per dead state: the mark it types by itself |
//! |     | 6 each | per step, sorted: a dead state, the next symbol, the result |
//!
//! A page is two 64-bit masks of keys (where Caps Lock and Shift cancel each
//! other: without AltGr, then with it), a byte per key and seven zeros (the ASCII
//! character of the key in a command with Ctrl), and four symbols per key: plain,
//! with Shift, with AltGr, with both. A symbol is a UTF-16 unit, zero for
//! nothing, or `DEAD` plus the number of a dead state. `KEYS` orders the keys.

pub const SYSCALL: u64 = 431;

/// The largest file of one layout.
pub const MAX_BYTES: usize = 4096;

/// What tells layouts apart: country and variant, `pl` or `pl-qwertz`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code([u8; Self::BYTES]);
impl Code {
    pub const BYTES: usize = 24;
    pub const US: Self = {
        let mut bytes = [0; Self::BYTES];
        bytes[0] = b'u';
        bytes[1] = b's';
        Self(bytes)
    };
    /// Lowercase ASCII letters, digits and `-`, then zeros.
    pub fn from_bytes(bytes: [u8; Self::BYTES]) -> Option<Self> {
        let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        padded(&bytes)?.bytes().all(plain).then_some(Self(bytes))
    }
    pub fn parse(code: &str) -> Option<Self> {
        let mut bytes = [0; Self::BYTES];
        bytes
            .get_mut(..code.len())?
            .copy_from_slice(code.as_bytes());
        Self::from_bytes(bytes)
    }
    pub fn bytes(&self) -> [u8; Self::BYTES] {
        self.0
    }
    pub fn as_str(&self) -> &str {
        padded(&self.0).unwrap_or("")
    }
    /// As three arguments of a system call.
    pub fn words(&self) -> [u64; 3] {
        [0, 8, 16].map(|at| u64::from_le_bytes(self.0[at..at + 8].try_into().unwrap()))
    }
    pub fn from_words(words: [u64; 3]) -> Option<Self> {
        let mut bytes = [0; Self::BYTES];
        for (word, out) in words.iter().zip(bytes.chunks_exact_mut(8)) {
            out.copy_from_slice(&word.to_le_bytes());
        }
        Self::from_bytes(bytes)
    }
}

/// Dead keys, and longer beginnings of a sequence, stand for no character: they
/// are numbered in a range that no character has.
pub const DEAD: u16 = 0xd800;
/// The keys that type something: the letters, 1 to 0, Space, `-=[]\;'` and the
/// key left of 1, `,./`, and the key beside the left Shift of European keyboards.
pub const KEYS: usize = 49;

/// The right Alt reaches the third and fourth symbol of a key.
pub const ALTGR: u8 = 1;
/// The layout types no Latin letters and has a second page with them.
pub const LATIN: u8 = 2;
/// `ALTGR` of the second page.
pub const LATIN_ALTGR: u8 = 4;

const MAGIC: &[u8; 8] = b"OSKB0001";
const HEAD: usize = 136;
const COMMANDS: usize = 16;
const SYMBOLS: usize = COMMANDS + 56;
const PAGE: usize = SYMBOLS + KEYS * 8;

/// The place of a HID usage among the keys that type something.
pub fn key(usage: u8) -> Option<usize> {
    Some(usize::from(match usage {
        // Letters, then one to nine and zero.
        0x04..=0x27 => usage - 0x04,
        0x2c..=0x31 => usage - 0x2c + 36,
        // The key beside Enter has another number on a European keyboard.
        0x32 => 41,
        0x33..=0x38 => usage - 0x33 + 42,
        0x64 => 48,
        _ => return None,
    }))
}
pub fn dead(symbol: u16) -> bool {
    symbol & 0xf800 == DEAD
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}
fn padded(bytes: &[u8]) -> Option<&str> {
    let length = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let (text, rest) = bytes.split_at(length);
    let text = core::str::from_utf8(text).ok()?;
    let clean = !text.is_empty() && !text.chars().any(char::is_control);
    (clean && rest.iter().all(|b| *b == 0)).then_some(text)
}

/// Reusable storage for a validated layout. Readers borrow the slot, so a
/// replacement can reuse its bytes as soon as the last reader is finished.
pub struct LayoutBuffer {
    length: u16,
    bytes: [u8; MAX_BYTES],
}
impl LayoutBuffer {
    pub const EMPTY: Self = Self {
        length: 0,
        bytes: [0; MAX_BYTES],
    };

    pub fn store(&mut self, layout: Layout<'_>) {
        let bytes = layout.bytes();
        self.bytes[..bytes.len()].copy_from_slice(bytes);
        self.length = bytes.len() as u16;
    }
    pub fn get(&self) -> Option<Layout<'_>> {
        (self.length != 0).then(|| Layout {
            bytes: &self.bytes[..usize::from(self.length)],
        })
    }
    pub fn clear(&mut self) {
        self.length = 0;
    }
}
const _: () = assert!(MAX_BYTES <= u16::MAX as usize);

/// The checked file of one layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout<'a> {
    bytes: &'a [u8],
}
impl Layout<'_> {
    pub const NAME_BYTES: usize = 48;
}
impl<'a> Layout<'a> {
    /// Nothing in the file is trusted before this: whatever it says, a key types
    /// a visible character, starts one known sequence, or does nothing.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if !(HEAD + PAGE..=MAX_BYTES).contains(&bytes.len()) || &bytes[..8] != MAGIC {
            return None;
        }
        let layout = Self { bytes };
        Code::from_bytes(bytes[8..32].try_into().unwrap())?;
        padded(&bytes[32..80])?;
        padded(&bytes[80..128])?;
        let flags = bytes[128];
        if flags & !(ALTGR | LATIN | LATIN_ALTGR) != 0
            || flags & LATIN_ALTGR != 0 && flags & LATIN == 0
            || bytes[132..136] != [0; 4]
            || bytes.len() != layout.steps_at() + layout.steps() * 6
        {
            return None;
        }
        let mark = |symbol: u16| char::from_u32(symbol.into()).is_some_and(|c| !c.is_control());
        let known = |symbol: u16| {
            symbol == 0
                || mark(symbol)
                || dead(symbol) && usize::from(symbol - DEAD) < layout.states()
        };
        for page in 0..layout.pages() {
            let page = &bytes[HEAD + page * PAGE..][..PAGE];
            let masks = [0, 8].map(|at| u64::from_le_bytes(page[at..at + 8].try_into().unwrap()));
            let commands = &page[COMMANDS..SYMBOLS];
            if masks.iter().any(|mask| mask >> KEYS != 0)
                || commands[KEYS..] != [0; SYMBOLS - COMMANDS - KEYS]
                || commands[..KEYS]
                    .iter()
                    .any(|c| !matches!(c, 0 | 0x20..=0x7e) || c.is_ascii_uppercase())
                || (0..KEYS * 4).any(|at| !known(u16_at(page, SYMBOLS + at * 2)))
            {
                return None;
            }
        }
        if (0..layout.states()).any(|state| !mark(layout.mark(DEAD + state as u16))) {
            return None;
        }
        let mut before = None;
        for step in 0..layout.steps() {
            let (state, symbol, result) = layout.step(step);
            if !dead(state)
                || symbol == 0
                || result == 0
                || ![state, symbol, result].into_iter().all(known)
                || before.is_some_and(|before| before >= (state, symbol))
            {
                return None;
            }
            before = Some((state, symbol));
        }
        Some(layout)
    }
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
    /// The very same file, not only an equal one.
    pub fn same(&self, other: &Self) -> bool {
        core::ptr::eq(self.bytes, other.bytes)
    }
    pub fn code(&self) -> Code {
        Code(self.bytes[8..32].try_into().unwrap())
    }
    pub fn name(&self, polish: bool) -> &'a str {
        let at = if polish { 80 } else { 32 };
        padded(&self.bytes[at..at + Self::NAME_BYTES]).unwrap_or("")
    }
    /// The name in the language of the system. The file has the English and the
    /// Polish one; the pack of a language carries the others under the English one.
    pub fn label(&self) -> &'a str {
        use osaiku_ui::language::{current, pack, PL};
        let (english, tag) = (self.name(false), current());
        if tag == PL {
            return self.name(true);
        }
        let id = osaiku_ui::symbol(english);
        pack::installed(tag)
            .and_then(|p| p.text(id, id))
            .filter(|name| name.len() <= Self::NAME_BYTES)
            .unwrap_or(english)
    }
    /// Whether it has a second page, for Latin letters.
    pub fn has_latin(&self) -> bool {
        self.bytes[128] & LATIN != 0
    }
    /// Whether the right Alt is AltGr on this page.
    pub fn altgr(&self, latin: bool) -> bool {
        let flag = if latin && self.has_latin() {
            LATIN_ALTGR
        } else {
            ALTGR
        };
        self.bytes[128] & flag != 0
    }
    fn pages(&self) -> usize {
        1 + usize::from(self.has_latin())
    }
    fn states(&self) -> usize {
        self.bytes[129].into()
    }
    fn steps(&self) -> usize {
        u16_at(self.bytes, 130).into()
    }
    fn states_at(&self) -> usize {
        HEAD + self.pages() * PAGE
    }
    fn steps_at(&self) -> usize {
        self.states_at() + self.states() * 2
    }
    fn page(&self, latin: bool) -> &'a [u8] {
        let page = usize::from(latin && self.has_latin());
        &self.bytes[HEAD + page * PAGE..][..PAGE]
    }
    fn at(&self, latin: bool, key: usize, level: usize) -> u16 {
        u16_at(self.page(latin), SYMBOLS + (key * 4 + level) * 2)
    }
    /// The symbol of a key under these modifiers.
    pub fn symbol(&self, latin: bool, key: usize, held: Held) -> u16 {
        let mask = &self.page(latin)[usize::from(held.altgr) * 8..][..8];
        let mask = u64::from_le_bytes(mask.try_into().unwrap());
        // On the other keys Caps Lock types a capital, if there is one.
        let swapped = held.caps_lock && mask >> key & 1 != 0;
        let level = usize::from(held.shift != swapped) + 2 * usize::from(held.altgr);
        let symbol = self.at(latin, key, level);
        if held.caps_lock && !swapped {
            capital(symbol)
        } else {
            symbol
        }
    }
    /// The ASCII character of a key in a command with Ctrl, zero for none:
    /// commands go by the letter that is printed on the key.
    pub fn command(&self, latin: bool, key: usize, shift: bool) -> u8 {
        let face = self.page(latin)[COMMANDS + key];
        if !shift || face == 0 {
            return face;
        }
        if face.is_ascii_lowercase() {
            return face.to_ascii_uppercase();
        }
        u8::try_from(self.at(latin, key, 1))
            .ok()
            .filter(u8::is_ascii_graphic)
            .unwrap_or(face)
    }
    /// The mark a dead state types when the next key does not go with it.
    pub fn mark(&self, state: u16) -> u16 {
        u16_at(self.bytes, self.states_at() + usize::from(state - DEAD) * 2)
    }
    fn step(&self, index: usize) -> (u16, u16, u16) {
        let at = self.steps_at() + index * 6;
        let read = |at| u16_at(self.bytes, at);
        (read(at), read(at + 2), read(at + 4))
    }
    /// What a dead state and the next symbol make.
    pub fn compose(&self, state: u16, symbol: u16) -> Option<u16> {
        let (mut low, mut high) = (0, self.steps());
        while low < high {
            let middle = (low + high) / 2;
            let (a, b, result) = self.step(middle);
            match (a, b).cmp(&(state, symbol)) {
                core::cmp::Ordering::Equal => return Some(result),
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
            }
        }
        None
    }
}
/// What is held or on while a key is pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub shift: bool,
    pub altgr: bool,
    pub caps_lock: bool,
}
fn capital(symbol: u16) -> u16 {
    let Some(small) = char::from_u32(symbol.into()) else {
        return symbol;
    };
    if small == 'ß' {
        return 'ẞ' as u16;
    }
    let mut capital = small.to_uppercase();
    match (capital.next(), capital.next()) {
        (Some(c), None) => u16::try_from(u32::from(c)).unwrap_or(symbol),
        _ => symbol,
    }
}

/// Many layouts in one file: `OSKL0001`, their number, then where each begins
/// and its length, all 32-bit, then the files themselves.
#[derive(Clone, Copy, Debug)]
pub struct Library<'a> {
    bytes: &'a [u8],
}
impl<'a> Library<'a> {
    pub const MAX_LAYOUTS: usize = 256;
    pub const MAX_BYTES: usize = 1024 * 1024;

    /// Every layout in it is checked here.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if !(12..=Self::MAX_BYTES).contains(&bytes.len()) || &bytes[..8] != b"OSKL0001" {
            return None;
        }
        let library = Self { bytes };
        let count = library.count();
        if !(1..=Self::MAX_LAYOUTS).contains(&count) || bytes.len() < 12 + count * 8 {
            return None;
        }
        (0..count)
            .all(|i| library.slice(i).is_some_and(|b| Layout::parse(b).is_some()))
            .then_some(library)
    }
    fn u32_at(&self, at: usize) -> usize {
        u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap()) as usize
    }
    fn count(&self) -> usize {
        self.u32_at(8)
    }
    fn slice(&self, index: usize) -> Option<&'a [u8]> {
        let (at, length) = (self.u32_at(12 + index * 8), self.u32_at(16 + index * 8));
        self.bytes.get(at..at.checked_add(length)?)
    }
    pub fn layouts(self) -> impl Iterator<Item = Layout<'a>> {
        (0..self.count()).filter_map(move |i| self.slice(i).map(|bytes| Layout { bytes }))
    }
}

/// Copy a layout of the list to a buffer: its number or `IN_USE`, the buffer and
/// its length. The answer is the length of the file, with `INSTALLED` for one that
/// an administrator installed. With `IN_USE` it has `MANAGES` in the session of an
/// administrator. Zero is the end of the list.
pub const READ: u64 = 1;
pub const IN_USE: u64 = u64::MAX;
pub const INSTALLED: u64 = 1 << 32;
pub const MANAGES: u64 = 1 << 33;
/// So many layouts can be installed.
pub const MAX_INSTALLED: usize = 32;
/// Use a layout of the list from the next key on: the words of its code. It is
/// the choice of the person whose session is open. Needs
/// `permission::KEYBOARD_LAYOUT_WRITE`, as do the two after it.
pub const CHOOSE: u64 = 2;
/// Add a file to the list for everybody: the file and its length. It takes the
/// place of a layout with the same code. Only in the session of an administrator,
/// as is the next. The system checks the file, then saves it; ask for the
/// `OUTCOME`.
pub const INSTALL: u64 = 3;
/// Remove an installed layout: the words of its code.
pub const REMOVE: u64 = 4;
/// Zero when the last file is saved or removed, `WAIT` before that, or an error.
pub const OUTCOME: u64 = 5;
pub const WAIT: u64 = 1;
/// The input service alone: the `Library` of the system and its length.
pub const SHIPPED: u64 = 6;

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod calls {
    use super::*;

    fn result(answer: u64) -> Result<(), isize> {
        match answer as isize {
            0 => Ok(()),
            error => Err(error),
        }
    }
    /// A layout by its number in the list and whether an administrator installed
    /// it, or the one `IN_USE` and whether this person may install others.
    pub fn read(index: u64, out: &mut [u8; MAX_BYTES]) -> Option<(Layout<'_>, bool)> {
        let arguments = [READ, index, out.as_mut_ptr() as u64, MAX_BYTES as u64, 0];
        // SAFETY: the system writes at most the given length into the buffer.
        let answer = unsafe { crate::raw::syscall(SYSCALL, arguments) };
        let flags = INSTALLED | MANAGES;
        let length = usize::try_from(answer & !flags).ok()?;
        Some((Layout::parse(out.get(..length)?)?, answer & flags != 0))
    }
    pub fn choose(code: Code) -> Result<(), isize> {
        let [a, b, c] = code.words();
        // SAFETY: there are no pointers.
        result(unsafe { crate::raw::syscall(SYSCALL, [CHOOSE, a, b, c, 0]) })
    }
    pub fn install(file: &[u8]) -> Result<(), isize> {
        let arguments = [INSTALL, file.as_ptr() as u64, file.len() as u64, 0, 0];
        // SAFETY: the system only reads the given bytes, during the call.
        result(unsafe { crate::raw::syscall(SYSCALL, arguments) })
    }
    pub fn remove(code: Code) -> Result<(), isize> {
        let [a, b, c] = code.words();
        // SAFETY: there are no pointers.
        result(unsafe { crate::raw::syscall(SYSCALL, [REMOVE, a, b, c, 0]) })
    }
    pub fn ship(library: &[u8]) -> Result<(), isize> {
        let arguments = [SHIPPED, library.as_ptr() as u64, library.len() as u64, 0, 0];
        // SAFETY: the system only reads the given bytes, during the call.
        result(unsafe { crate::raw::syscall(SYSCALL, arguments) })
    }
    /// None while the system still works on it.
    pub fn outcome() -> Option<Result<(), isize>> {
        // SAFETY: there are no pointers.
        let answer = unsafe { crate::raw::syscall(SYSCALL, [OUTCOME, 0, 0, 0, 0]) };
        (answer != WAIT).then(|| result(answer))
    }
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub use calls::*;
