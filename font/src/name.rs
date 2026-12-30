//! Names stored in a font.

use crate::data::Data;

/// Records looked at and characters read, far more than real fonts have.
const MAX_RECORDS: u16 = 4096;
const MAX_CHARS: usize = 128;

/// A short name. Longer ones are cut after a character.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    bytes: [u8; 64],
    len: u8,
}

impl Name {
    const EMPTY: Self = Self {
        bytes: [0; 64],
        len: 0,
    };

    pub fn as_str(&self) -> &str {
        let bytes = self.bytes.get(..usize::from(self.len)).unwrap_or_default();
        core::str::from_utf8(bytes).unwrap_or_default()
    }

    fn collect(chars: impl Iterator<Item = char>) -> Self {
        let mut out = Self::EMPTY;
        for c in chars.take(MAX_CHARS).filter(|c| !c.is_control()) {
            let at = usize::from(out.len);
            if at + c.len_utf8() > out.bytes.len() {
                break;
            }
            out.len += c.encode_utf8(&mut out.bytes[at..]).len() as u8;
        }
        out
    }
}

impl core::fmt::Debug for Name {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        self.as_str().fmt(f)
    }
}

/// The best English name, preferring the first of the two identifiers.
pub(crate) fn find(table: Data, ids: [u16; 2]) -> Name {
    let mut best = (0, Name::EMPTY);
    for i in 0..table.u16(2).unwrap_or(0).min(MAX_RECORDS) {
        if let Some((rank, name)) = record(table, usize::from(i), ids) {
            if rank > best.0 && name.len > 0 {
                best = (rank, name);
            }
        }
    }
    best.1
}

fn record(table: Data, i: usize, ids: [u16; 2]) -> Option<(u8, Name)> {
    let record = table.from(6 + 12 * i)?;
    let id = record.u16(6)?;
    let wanted = ids.iter().position(|v| *v == id)?;
    let platform = record.u16(0)?;
    let rank = match (platform, record.u16(4)?) {
        (3, 0x409) => 4,
        (0, _) => 3,
        (3, _) => 2,
        (1, 0) => 1,
        _ => return None,
    };
    let start = usize::from(table.u16(4)?) + usize::from(record.u16(10)?);
    let text = table.part(start, usize::from(record.u16(8)?))?.0;
    let name = if platform == 1 {
        let chars = text.iter().map(|b| char::from(*b));
        Name::collect(chars.filter(char::is_ascii))
    } else {
        let units = text
            .chunks_exact(2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]));
        Name::collect(char::decode_utf16(units).map(|c| c.unwrap_or('?')))
    };
    Some((if wanted == 0 { rank + 4 } else { rank }, name))
}
