#![no_std]
#![forbid(unsafe_code)]
//! TrueType and OpenType fonts, written from the OpenType 1.9 specification:
//! head, maxp, hhea, hmtx, OS/2, post, name, cmap (formats 4, 6 and 12), glyf and
//! loca, CFF with Type 2 charstrings, kern (format 0) and GPOS pair adjustment.
//! The constants of the synthetic bold and italic come from PhotoCraft 54f3d75,
//! crates/text/src/render.rs.
//!
//! Fonts are files of the person, so nothing in them is trusted: every read is
//! checked, every search is bounded and a damaged glyph is left out or drawn in
//! part. There is no allocation: a [`Font`] borrows the file.
//!
//! A program that draws shapes of its own takes the outlines from
//! [`Font::letter`]. For letters on the screen, [`Font::ink`] says how large the
//! picture of one is and [`Font::cover`] draws it.
//!
//! What it does not do: letters that join or change with their neighbours, as in
//! Arabic and Devanagari, and other instances of a variable font than its default.

mod bold;
mod cff;
mod cmap;
mod cover;
mod data;
mod glyf;
mod kern;
mod name;

pub use cover::{Ink, Look};
pub use name::Name;

use data::Data;

/// Something that receives an outline. A contour starts with `move_to`.
pub trait Outline {
    fn move_to(&mut self, to: (f32, f32));
    fn line_to(&mut self, to: (f32, f32));
    fn quad_to(&mut self, control: (f32, f32), to: (f32, f32));
    fn cubic_to(&mut self, first: (f32, f32), second: (f32, f32), to: (f32, f32));
    fn close(&mut self);
}

/// Slant of the synthetic italic, tan 12 degrees.
pub const SLANT: f32 = 0.212_556_56;
/// What synthetic bold adds to every advance, in ems.
pub const BOLD_ADVANCE: f32 = 55.0 / 2048.0;

/// A parsed font. Borrows the file and holds only offsets into it.
#[derive(Clone, Copy)]
pub struct Font<'a> {
    /// Font units per em.
    pub units: f32,
    /// Reach of a line above and below the baseline in font units.
    pub ascent: f32,
    pub descent: f32,
    pub glyphs: u16,
    /// Top and thickness of the lines under and through text, in font units above
    /// the baseline.
    pub underline: (f32, f32),
    pub strike: (f32, f32),
    /// From 1 to 1000. 400 is regular and 700 is bold.
    pub weight: u16,
    /// Slanted by its own shapes.
    pub italic: bool,
    metrics: Data<'a>,
    long_metrics: u16,
    cmap: cmap::Cmap<'a>,
    kern: kern::Kern<'a>,
    names: Data<'a>,
    shapes: Shapes<'a>,
}

/// Where the outlines live.
#[derive(Clone, Copy)]
enum Shapes<'a> {
    Glyf(glyf::Glyf<'a>),
    Cff(cff::Cff<'a>),
}

/// The table directory.
struct Tables<'a> {
    file: Data<'a>,
    records: Data<'a>,
    count: usize,
}

impl<'a> Tables<'a> {
    fn new(file: Data<'a>) -> Option<Self> {
        // A collection holds several fonts, take the first one.
        let start = if file.tag(0)? == *b"ttcf" {
            file.u32(12)? as usize
        } else {
            0
        };
        let kind = file.tag(start)?;
        if ![*b"\0\x01\0\0", *b"true", *b"OTTO"].contains(&kind) {
            return None;
        }
        Some(Self {
            file,
            count: usize::from(file.u16(start.checked_add(4)?)?),
            records: file.from(start.checked_add(12)?)?,
        })
    }

    fn get(&self, tag: &[u8; 4]) -> Option<Data<'a>> {
        let i = (0..self.count).find(|i| self.records.tag(16 * i) == Some(*tag))?;
        let start = self.records.u32(16 * i + 8)? as usize;
        let len = self.records.u32(16 * i + 12)? as usize;
        self.file.part(start, len)
    }
}

impl<'a> Font<'a> {
    /// None for a file that is no font or lacks a table that text needs.
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        let tables = Tables::new(Data(data))?;
        let head = tables.get(b"head")?;
        let units = head.u16(18)?;
        if !(16..=16384).contains(&units) {
            return None;
        }
        let units = f32::from(units);
        let hhea = tables.get(b"hhea")?;
        let os2 = tables.get(b"OS/2").unwrap_or_default();
        let post = tables.get(b"post").unwrap_or_default();
        let shapes = match (tables.get(b"glyf"), tables.get(b"loca")) {
            (Some(glyf), Some(loca)) => {
                Shapes::Glyf(glyf::Glyf::new(glyf, loca, head.i16(50)? != 0))
            }
            _ => Shapes::Cff(cff::Cff::new(tables.get(b"CFF ")?)?),
        };
        let (ascent, descent) = heights(hhea, os2, units);
        Some(Self {
            units,
            ascent,
            descent,
            glyphs: tables.get(b"maxp")?.u16(4)?,
            underline: bar(post, 8, 10, units).unwrap_or((units * -0.1, units * 0.05)),
            strike: bar(os2, 28, 26, units).unwrap_or((units * 0.3, units * 0.05)),
            weight: os2.u16(4).filter(|w| (1..=1000).contains(w)).unwrap_or(400),
            italic: os2.u16(62).unwrap_or(0) & 0x201 != 0 || head.u16(44).unwrap_or(0) & 2 != 0,
            metrics: tables.get(b"hmtx")?,
            long_metrics: hhea.u16(34)?,
            cmap: cmap::Cmap::new(tables.get(b"cmap")?)?,
            kern: kern::Kern::new(tables.get(b"kern"), tables.get(b"GPOS")),
            names: tables.get(b"name").unwrap_or_default(),
            shapes,
        })
    }

    /// The glyph for a character, 0 (the "missing" box) when there is none.
    pub fn glyph(&self, c: char) -> u16 {
        let glyph = self.cmap.find(c as u32).unwrap_or(0);
        if glyph < self.glyphs {
            glyph
        } else {
            0
        }
    }

    /// Distance to the next glyph in font units.
    pub fn advance(&self, glyph: u16) -> f32 {
        let last = self.long_metrics.saturating_sub(1);
        let at = 4 * usize::from(glyph.min(last));
        self.metrics.u16(at).map_or(0.0, f32::from)
    }

    /// Correction of that distance for a pair of glyphs.
    pub fn kerning(&self, left: u16, right: u16) -> f32 {
        self.kern.pair(left, right) as f32
    }

    /// Send the outline of a glyph in font units, y pointing up. A damaged
    /// glyph arrives in part.
    pub fn outline(&self, glyph: u16, out: &mut dyn Outline) {
        if glyph >= self.glyphs {
            return;
        }
        match &self.shapes {
            Shapes::Glyf(shapes) => shapes.outline(glyph, out),
            Shapes::Cff(shapes) => shapes.outline(glyph, out),
        }
    }

    /// The same for a letter made bold: moved outwards by `thick`, see
    /// [`Font::thickness`].
    pub fn letter(&self, glyph: u16, thick: Option<f32>, out: &mut dyn Outline) {
        if let Some(thick) = thick {
            let mut area = bold::Area::default();
            self.outline(glyph, &mut area);
            self.outline(glyph, &mut bold::Bold::new(out, thick, area.sum));
        } else {
            self.outline(glyph, out);
        }
    }

    /// How far synthetic bold moves an outline, in font units. Upstream's
    /// thickening: a seventy-second of the size, more when small.
    pub fn thickness(&self, size: f32) -> f32 {
        (size / 72.0).max((size / 40.0).min(0.45)) * self.units / size
    }

    /// Outer contours run clockwise in TrueType outlines and the other way in
    /// PostScript ones.
    pub fn is_clockwise(&self) -> bool {
        matches!(self.shapes, Shapes::Glyf(_))
    }

    /// Family name, for example "Inter".
    pub fn family(&self) -> Name {
        name::find(self.names, [16, 1])
    }

    /// Style within the family, for example "Regular".
    pub fn style(&self) -> Name {
        name::find(self.names, [17, 2])
    }
}

fn number(table: Data, at: usize) -> Option<f32> {
    table.i16(at).map(f32::from)
}

/// Ascent and descent of a line, both positive.
fn heights(hhea: Data, os2: Data, units: f32) -> (f32, f32) {
    let read = |main: usize, spare: usize| {
        let value = number(hhea, main).filter(|v| *v != 0.0);
        value.or(number(os2, spare)).unwrap_or(0.0)
    };
    let (up, down) = (read(4, 68).max(0.0), (-read(6, 70)).max(0.0));
    if up + down > 0.0 {
        (up, down)
    } else {
        (units * 0.8, units * 0.2)
    }
}

/// Top and thickness of a line drawn with text, from their two fields.
fn bar(table: Data, top: usize, thick: usize, units: f32) -> Option<(f32, f32)> {
    let (top, thick) = (number(table, top)?, number(table, thick)?);
    (thick > 0.0).then(|| (top, thick.min(units)))
}

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests;
