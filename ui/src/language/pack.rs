//! Immutable catalogs of one language each. Offsets and strings are checked before publication.
use super::format;
use core::sync::atomic::{AtomicUsize, Ordering};
use spin::Once;

pub const MAX_PACKS: usize = 16;
// Immutable text can outlive a language change; bound cached old revisions as well.
const MAX_RESIDENT_REVISIONS: usize = 64;
pub const MAX_BYTES: usize = 512 * 1024;
/// How large the texts of one program may be: a file `locales/<tag>.toml`, and how
/// many texts are in it.
pub const MAX_SOURCE_BYTES: usize = 128 * 1024;
pub const MAX_SOURCE_TEXTS: usize = 2048;
/// The pack of such a file.
pub const MAX_COMPILED: usize = HEADER + MAX_SOURCE_TEXTS * ROW + MAX_SOURCE_BYTES;
// A process may overlay one signed application catalog on a full system pack.
pub const MAX_VIEW_BYTES: usize = MAX_BYTES + MAX_COMPILED;
const HEADER: usize = 48;
const ROW: usize = 16;
const MAGIC: &[u8; 8] = b"OSLANGP1";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct Tag([u8; 32]);
impl Tag {
    pub const EMPTY: Self = Self([0; 32]);
    pub const EN: Self = {
        let mut bytes = [0; 32];
        bytes[0] = b'e';
        bytes[1] = b'n';
        Self(bytes)
    };
    pub fn parse(name: &str) -> Option<Self> {
        let mut parts = name.split('-');
        let first = parts.next()?;
        if name.len() > 31
            || !(2..=8).contains(&first.len())
            || !first.bytes().all(|b| b.is_ascii_lowercase())
            || !parts
                .all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return None;
        }
        let mut result = Self::EMPTY;
        result.0[..name.len()].copy_from_slice(name.as_bytes());
        Some(result)
    }
    pub fn bytes(self) -> [u8; 32] {
        self.0
    }
    pub fn from_bytes(bytes: [u8; 32]) -> Option<Self> {
        let n = bytes.iter().position(|b| *b == 0)?;
        let tag = Self::parse(core::str::from_utf8(&bytes[..n]).ok()?)?;
        (tag.0 == bytes).then_some(tag)
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.0[..self.0.iter().position(|b| *b == 0).unwrap_or(32)]).unwrap()
    }
    /// The language without its variants in capitals, as the taskbar shows it: "DE".
    pub fn code(self) -> [u8; 32] {
        let end = self.0.iter().position(|b| matches!(b, 0 | b'-'));
        let mut code = [0; 32];
        for (to, from) in code.iter_mut().zip(&self.0[..end.unwrap_or(0)]) {
            *to = from.to_ascii_uppercase();
        }
        code
    }
    /// Whether a pack can have this language. English is in the programs.
    pub fn translated(self) -> bool {
        !matches!(self, Self::EMPTY | Self::EN)
    }
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}
fn position(data: &[u8], rows: usize, id: u32) -> usize {
    let (mut lo, mut hi) = (0, rows);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if word(data, HEADER + mid * ROW) < id {
            lo = mid + 1
        } else {
            hi = mid
        }
    }
    lo
}

#[derive(Clone, Copy)]
pub struct Pack<'a> {
    bytes: &'a [u8],
    pub tag: Tag,
    pub handle: u64,
    count: usize,
}
impl<'a> Pack<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if !(HEADER..=MAX_VIEW_BYTES).contains(&bytes.len()) || &bytes[..8] != MAGIC {
            return None;
        }
        let name = &bytes[8..40];
        let end = name.iter().position(|b| *b == 0)?;
        let tag = Tag::parse(core::str::from_utf8(&name[..end]).ok()?)?;
        if !tag.translated() || name[end..].iter().any(|b| *b != 0) || bytes[44..48] != [0; 4] {
            return None;
        }
        let count = word(bytes, 40) as usize;
        if count == 0 || count > (bytes.len() - HEADER) / ROW {
            return None;
        }
        let mut last = None;
        for i in 0..count {
            let at = HEADER + i * ROW;
            let id = word(bytes, at);
            let start = word(bytes, at + 8) as usize;
            let len = word(bytes, at + 12) as usize;
            if last.is_some_and(|p| p >= id) || start < HEADER + count * ROW {
                return None;
            }
            let value = core::str::from_utf8(bytes.get(start..start.checked_add(len)?)?).ok()?;
            if !format::label(value) || format::parameters(value).is_none() {
                return None;
            }
            last = Some(id);
        }
        // A revision identifies immutable bytes in caches. Storage checks tag and content
        // before admitting a duplicate. The authenticated volume supplies integrity.
        let hash = bytes.iter().fold(0xcbf29ce484222325u64, |v, b| {
            (v ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        });
        Some(Self {
            bytes,
            tag,
            count,
            handle: (hash & ((1 << 62) - 1)) | (1 << 62),
        })
    }
    pub fn bytes(self) -> &'a [u8] {
        self.bytes
    }
    pub fn text(self, id: u32, source: u32) -> Option<&'a str> {
        let i = position(self.bytes, self.count, id);
        let at = HEADER + i * ROW;
        if i == self.count || word(self.bytes, at) != id || word(self.bytes, at + 4) != source {
            return None;
        }
        let start = word(self.bytes, at + 8) as usize;
        let len = word(self.bytes, at + 12) as usize;
        core::str::from_utf8(&self.bytes[start..start + len]).ok()
    }
}

/// Merge sorted immutable tables. A publisher can replace records only in the
/// snapshot returned to its own process. Both inputs have already been checked.
pub struct Overlay<'a> {
    base: Option<Pack<'a>>,
    vendor: Pack<'a>,
}
impl<'a> Overlay<'a> {
    pub fn new(base: Option<Pack<'a>>, vendor: Pack<'a>) -> Option<Self> {
        base.is_none_or(|p| p.tag == vendor.tag)
            .then_some(Self { base, vendor })
    }
    fn rows(&self) -> impl Iterator<Item = (u32, u32, &'a [u8])> + '_ {
        let mut a = self
            .base
            .into_iter()
            .flat_map(|p| (0..p.count).map(move |i| p.row(i)))
            .peekable();
        let v = self.vendor;
        let mut b = (0..v.count).map(move |i| v.row(i)).peekable();
        core::iter::from_fn(move || match (a.peek(), b.peek()) {
            (Some(x), Some(y)) if x.0 < y.0 => a.next(),
            (Some(x), Some(y)) if x.0 == y.0 => {
                a.next();
                b.next()
            }
            (_, Some(_)) => b.next(),
            _ => a.next(),
        })
    }
    pub fn size(&self) -> usize {
        HEADER + self.rows().map(|(_, _, v)| ROW + v.len()).sum::<usize>()
    }
    pub fn write(&self, out: &mut [u8]) -> Option<()> {
        if out.len() > MAX_VIEW_BYTES {
            return None;
        }
        let count = self.rows().count();
        let mut offset = HEADER + count * ROW;
        out.get_mut(..HEADER)?
            .copy_from_slice(&self.vendor.bytes[..HEADER]);
        out[40..44].copy_from_slice(&(count as u32).to_le_bytes());
        for (i, (id, source, value)) in self.rows().enumerate() {
            let at = HEADER + i * ROW;
            let fields = [id, source, offset as u32, value.len() as u32];
            for (dst, field) in out.get_mut(at..at + ROW)?.chunks_exact_mut(4).zip(fields) {
                dst.copy_from_slice(&field.to_le_bytes());
            }
            out.get_mut(offset..offset + value.len())?
                .copy_from_slice(value);
            offset += value.len();
        }
        (offset == out.len()).then_some(())
    }
}
impl<'a> Pack<'a> {
    fn row(self, index: usize) -> (u32, u32, &'a [u8]) {
        let at = HEADER + index * ROW;
        let offset = word(self.bytes, at + 8) as usize;
        let len = word(self.bytes, at + 12) as usize;
        (
            word(self.bytes, at),
            word(self.bytes, at + 4),
            &self.bytes[offset..offset + len],
        )
    }
}

pub struct Builder<'a> {
    data: &'a mut [u8],
    rows: usize,
    capacity: usize,
    end: usize,
}
impl<'a> Builder<'a> {
    pub fn new(data: &'a mut [u8], tag: Tag, capacity: usize) -> Option<Self> {
        let start = HEADER.checked_add(capacity.checked_mul(ROW)?)?;
        if !tag.translated() || start > data.len() || data.len() > MAX_BYTES {
            return None;
        }
        data[..HEADER].fill(0);
        data[..8].copy_from_slice(MAGIC);
        data[8..40].copy_from_slice(&tag.0);
        Some(Self {
            data,
            rows: 0,
            capacity,
            end: start,
        })
    }
    pub fn push(&mut self, id: u32, source: &str, value: &str) -> Option<()> {
        let args = format::parameters(source)?;
        if self.rows == self.capacity || !format::label(value) || format::parameters(value)? != args
        {
            return None;
        }
        let i = position(self.data, self.rows, id);
        let at = HEADER + i * ROW;
        if i < self.rows && word(self.data, at) == id {
            return None;
        }
        let end = self.end.checked_add(value.len())?;
        self.data
            .get_mut(self.end..end)?
            .copy_from_slice(value.as_bytes());
        self.data
            .copy_within(at..HEADER + self.rows * ROW, at + ROW);
        for (off, v) in [
            id,
            crate::symbol(source),
            self.end as u32,
            value.len() as u32,
        ]
        .into_iter()
        .enumerate()
        {
            self.data[at + 4 * off..at + 4 * off + 4].copy_from_slice(&v.to_le_bytes());
        }
        self.end = end;
        self.rows += 1;
        Some(())
    }
    pub fn finish(self) -> Option<&'a [u8]> {
        if self.rows == 0 {
            return None;
        }
        let gap = (self.capacity - self.rows) * ROW;
        self.data.copy_within(
            HEADER + self.capacity * ROW..self.end,
            HEADER + self.rows * ROW,
        );
        for i in 0..self.rows {
            let at = HEADER + i * ROW + 8;
            let offset = word(self.data, at) - gap as u32;
            self.data[at..at + 4].copy_from_slice(&offset.to_le_bytes());
        }
        self.data[40..44].copy_from_slice(&(self.rows as u32).to_le_bytes());
        Some(&self.data[..self.end - gap])
    }
}

// Message::text returns a process-lifetime borrow. Each activated immutable pack is
// retained once. The limit covers installed languages, including their cached text.
static RESIDENT: [Once<Pack<'static>>; MAX_RESIDENT_REVISIONS] =
    [const { Once::new() }; MAX_RESIDENT_REVISIONS];
pub fn installed(handle: u64) -> Option<Pack<'static>> {
    // Consecutive labels normally share one pack. This index is just a hint:
    // Once publishes the immutable contents, and we always check the handle.
    static RECENT: AtomicUsize = AtomicUsize::new(0);
    if let Some(pack) = RESIDENT[RECENT.load(Ordering::Relaxed)].get() {
        if pack.handle == handle {
            return Some(*pack);
        }
    }
    for (index, slot) in RESIDENT.iter().enumerate() {
        if let Some(pack) = slot.get().filter(|p| p.handle == handle) {
            RECENT.store(index, Ordering::Relaxed);
            return Some(*pack);
        }
    }
    None
}
/// The storage owner serializes publication, so it can reserve memory and check
/// snapshot capacity before committing the new file.
pub fn can_register(handle: u64) -> bool {
    RESIDENT
        .iter()
        .any(|slot| slot.get().is_none_or(|p| p.handle == handle))
}
pub fn register(handle: u64, freeze: impl FnOnce() -> Pack<'static>) -> bool {
    let mut freeze = Some(freeze);
    for slot in &RESIDENT {
        let pack = slot.call_once(|| {
            let pack = freeze.take().unwrap()();
            assert_eq!(pack.handle, handle);
            pack
        });
        if pack.handle == handle {
            return true;
        }
    }
    false
}
