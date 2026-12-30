//! From characters to glyph numbers.

use crate::data::{search, Data};

#[derive(Clone, Copy)]
pub(crate) struct Cmap<'a> {
    table: Data<'a>,
    format: u16,
    /// Codes sit in the private area from U+F000 on, as in old symbol fonts.
    symbol: bool,
    /// Only the shared first half of the Mac encoding is known.
    ascii: bool,
}

impl<'a> Cmap<'a> {
    /// Pick the subtable that covers most of Unicode.
    pub fn new(cmap: Data<'a>) -> Option<Self> {
        let mut best: Option<(u8, Self)> = None;
        for i in 0..usize::from(cmap.u16(2)?) {
            let at = 4 + 8 * i;
            let (platform, encoding) = (cmap.u16(at)?, cmap.u16(at + 2)?);
            let Some(table) = cmap.from(cmap.u32(at + 4)? as usize) else {
                continue;
            };
            let Some(format @ (4 | 6 | 12)) = table.u16(0) else {
                continue;
            };
            let rank = match (platform, encoding, format) {
                (3, 10, _) | (0, _, 12) => 5,
                (3, 1, _) => 4,
                (0, _, _) => 3,
                (3, 0, _) => 2,
                (1, 0, _) => 1,
                _ => continue,
            };
            if best.as_ref().is_none_or(|b| rank > b.0) {
                let found = Self {
                    table,
                    format,
                    symbol: rank == 2,
                    ascii: rank == 1,
                };
                best = Some((rank, found));
            }
        }
        best.map(|b| b.1)
    }

    pub fn find(&self, c: u32) -> Option<u16> {
        if self.ascii && c > 126 {
            return None;
        }
        let found = self.look(c);
        if self.symbol && found.is_none() && c < 256 {
            return self.look(c + 0xf000);
        }
        found
    }

    fn look(&self, c: u32) -> Option<u16> {
        let glyph = match self.format {
            4 => self.segments(u16::try_from(c).ok()?),
            6 => self.trimmed(c),
            _ => self.groups(c),
        };
        glyph.filter(|g| *g != 0)
    }

    /// Format 4: four lists with one entry per range of characters.
    fn segments(&self, c: u16) -> Option<u16> {
        let t = self.table;
        let size = usize::from(t.u16(6)?) & !1;
        let i = 2 * search(size / 2, c, |i| t.u16(14 + 2 * i))?;
        let start = t.u16(16 + size + i)?;
        let into = usize::from(c.checked_sub(start)?);
        let delta = t.u16(16 + 2 * size + i)?;
        let place = 16 + 3 * size + i;
        let range = usize::from(t.u16(place)?);
        if range == 0 {
            return Some(c.wrapping_add(delta));
        }
        // The offset counts from the field that holds it.
        match t.u16(place + range + 2 * into)? {
            0 => None,
            glyph => Some(glyph.wrapping_add(delta)),
        }
    }

    /// Format 6: one dense range.
    fn trimmed(&self, c: u32) -> Option<u16> {
        let i = c.checked_sub(u32::from(self.table.u16(6)?))?;
        (i < u32::from(self.table.u16(8)?)).then_some(())?;
        self.table.u16(10 + 2 * i as usize)
    }

    /// Format 12: sorted groups of 32-bit characters.
    fn groups(&self, c: u32) -> Option<u16> {
        let groups = self.table.from(16)?;
        let count = (self.table.u32(12)? as usize).min(groups.0.len() / 12);
        let at = 12 * search(count, c, |i| groups.u32(12 * i + 4))?;
        let into = c.checked_sub(groups.u32(at)?)?;
        u16::try_from(groups.u32(at + 8)?.checked_add(into)?).ok()
    }
}
