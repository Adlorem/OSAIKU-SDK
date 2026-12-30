//! Distances between pairs of glyphs, from the GPOS table when it has a kern
//! feature for Latin or default text, else from the old kern table.

use crate::data::{search, Data};

const MAX_LOOKUPS: usize = 8;
/// Subtables looked at per lookup. Real fonts have a few dozen.
const MAX_SUBTABLES: usize = 256;

#[derive(Clone, Copy)]
pub(crate) struct Kern<'a> {
    old: Data<'a>,
    lookups: [Data<'a>; MAX_LOOKUPS],
    count: usize,
}

impl<'a> Kern<'a> {
    pub fn new(old: Option<Data<'a>>, gpos: Option<Data<'a>>) -> Self {
        let mut out = Self {
            old: old.unwrap_or_default(),
            lookups: [Data::default(); MAX_LOOKUPS],
            count: 0,
        };
        // A damaged table keeps the lookups found before the damage.
        let _ = gpos.and_then(|gpos| out.collect(gpos));
        out
    }

    /// Remember the lookups of the kern feature.
    fn collect(&mut self, gpos: Data<'a>) -> Option<()> {
        let (scripts, features, lookups) = (gpos.link(4)?, gpos.link(6)?, gpos.link(8)?);
        let count = usize::from(scripts.u16(0)?);
        let script = |tag: [u8; 4]| {
            let i = (0..count).find(|i| scripts.tag(2 + 6 * i) == Some(tag))?;
            scripts.link(6 + 6 * i)
        };
        let language = script(*b"latn").or_else(|| script(*b"DFLT"))?.link(0)?;
        for i in 0..usize::from(language.u16(4)?) {
            let record = 2 + 6 * usize::from(language.u16(6 + 2 * i)?);
            if features.tag(record)? != *b"kern" {
                continue;
            }
            let feature = features.link(record + 4)?;
            for k in 0..usize::from(feature.u16(2)?) {
                let lookup = usize::from(feature.u16(4 + 2 * k)?);
                *self.lookups.get_mut(self.count)? = lookups.link(2 + 2 * lookup)?;
                self.count += 1;
            }
        }
        Some(())
    }

    /// Change of the advance of `left` before `right`, in font units.
    pub fn pair(&self, left: u16, right: u16) -> i32 {
        if self.count == 0 {
            return self.old_pair(left, right).unwrap_or(0);
        }
        self.lookups[..self.count]
            .iter()
            .filter_map(|l| lookup(*l, left, right))
            .map(i32::from)
            .sum()
    }

    fn old_pair(&self, left: u16, right: u16) -> Option<i32> {
        let (mut sum, mut at) = (0, 4);
        for _ in 0..self.old.u16(2)?.min(16) {
            let table = self.old.from(at)?;
            // Format 0, horizontal, a distance and not a minimum.
            if table.u16(4)? & 0xff07 == 1 {
                let count = usize::from(table.u16(6)?);
                let key = u32::from(left) << 16 | u32::from(right);
                let i = search(count, key, |i| table.u32(14 + 6 * i));
                if let Some(i) = i.filter(|i| table.u32(14 + 6 * i) == Some(key)) {
                    sum += i32::from(table.i16(18 + 6 * i)?);
                }
            }
            at += usize::from(table.u16(2)?);
        }
        Some(sum)
    }
}

/// The first subtable that knows the pair decides.
fn lookup(table: Data, left: u16, right: u16) -> Option<i16> {
    let kind = table.u16(0)?;
    let count = usize::from(table.u16(4)?).min(MAX_SUBTABLES);
    (0..count).find_map(|i| {
        let (mut kind, mut part) = (kind, table.link(6 + 2 * i)?);
        if kind == 9 {
            // A box around a subtable further away.
            kind = part.u16(2)?;
            part = part.from(part.u32(4)? as usize)?;
        }
        (kind == 2).then(|| adjustment(part, left, right)).flatten()
    })
}

fn adjustment(table: Data, left: u16, right: u16) -> Option<i16> {
    let covered = coverage(table.link(2)?, left)?;
    let (first, second) = (table.u16(4)?, table.u16(6)?);
    let size = |format: u16| 2 * (format & 0xff).count_ones() as usize;
    let both = size(first) + size(second);
    // The advance of the left glyph, after its two placement fields.
    let value = |data: Data, record: usize| {
        if first & 4 == 0 {
            Some(0)
        } else {
            data.i16(record + size(first & 3))
        }
    };
    if table.u16(0)? == 1 {
        let set = table.link(10 + 2 * covered)?;
        let record = |i: usize| 2 + i * (2 + both);
        let i = search(usize::from(set.u16(0)?), right, |i| set.u16(record(i)))?;
        (set.u16(record(i))? == right).then_some(())?;
        value(set, record(i) + 2)
    } else {
        let class = |at: usize, glyph: u16| {
            let found = table.link(at).and_then(|t| class_of(t, glyph));
            usize::from(found.unwrap_or(0))
        };
        let (a, b) = (class(8, left), class(10, right));
        let (rows, columns) = (usize::from(table.u16(12)?), usize::from(table.u16(14)?));
        (a < rows && b < columns).then_some(())?;
        value(table, 16 + (a * columns + b) * both)
    }
}

/// Position of a glyph in a coverage table.
fn coverage(table: Data, glyph: u16) -> Option<usize> {
    let count = usize::from(table.u16(2)?);
    if table.u16(0)? == 1 {
        let i = search(count, glyph, |i| table.u16(4 + 2 * i))?;
        return (table.u16(4 + 2 * i)? == glyph).then_some(i);
    }
    let at = 4 + 6 * search(count, glyph, |i| table.u16(6 + 6 * i))?;
    let into = glyph.checked_sub(table.u16(at)?)?;
    Some(usize::from(table.u16(at + 4)?) + usize::from(into))
}

fn class_of(table: Data, glyph: u16) -> Option<u16> {
    if table.u16(0)? == 1 {
        let i = glyph.checked_sub(table.u16(2)?)?;
        (i < table.u16(4)?).then_some(())?;
        return table.u16(6 + 2 * usize::from(i));
    }
    let count = usize::from(table.u16(2)?);
    let at = 4 + 6 * search(count, glyph, |i| table.u16(6 + 6 * i))?;
    (table.u16(at)? <= glyph).then_some(())?;
    table.u16(at + 4)
}
