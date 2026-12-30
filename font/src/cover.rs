//! Small pictures of letters, for text on the screen: the covered part of every
//! pixel, from signed areas. Contours that turn the same way may overlap.

use crate::{Font, Outline, BOLD_ADVANCE, SLANT};

/// Largest distance between a curve and its straight pieces, in pixels.
const FLATNESS: f32 = 0.05;
const MAX_PIECES: f32 = 64.0;
/// A letter with a side above this is no letter on a screen.
const MAX_SIDE: f32 = 2048.0;

/// How letters look.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    /// Pixels per em.
    pub size: f32,
    /// Made thicker or slanted here, for a family without such a style.
    pub bold: bool,
    pub italic: bool,
}

impl Look {
    pub const fn plain(size: f32) -> Self {
        Self {
            size,
            bold: false,
            italic: false,
        }
    }
}

/// Where the picture of a letter lies: its left and upper edge from the pen on the
/// baseline, y pointing down, and its size. Zero wide and high for a letter that
/// shows nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Ink {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
}

impl Ink {
    /// Bytes of the picture, one per pixel.
    pub const fn pixels(&self) -> usize {
        self.width * self.height
    }
    /// Numbers that [`Font::cover`] needs to work with.
    pub const fn cells(&self) -> usize {
        (self.width + 1) * self.height
    }
}

impl Font<'_> {
    /// Pixels from one letter to the next.
    pub fn step(&self, glyph: u16, look: &Look) -> f32 {
        let bold = if look.bold { BOLD_ADVANCE } else { 0.0 };
        (self.advance(glyph) / self.units + bold) * look.size
    }

    /// Where the picture of a letter lies.
    pub fn ink(&self, glyph: u16, look: &Look) -> Ink {
        let Some(map) = Map::new(self, look) else {
            return Ink::default();
        };
        let mut reach = Reach::NONE;
        let mut out = Mapped {
            map,
            out: &mut reach,
        };
        self.letter(glyph, map.thick, &mut out);
        let [left, top, right, bottom] = reach.0;
        if !(right - left <= MAX_SIDE && bottom - top <= MAX_SIDE && right > left && bottom > top) {
            return Ink::default();
        }
        let (left, top) = (libm::floorf(left), libm::floorf(top));
        Ink {
            left: left as i32,
            top: top as i32,
            width: (libm::ceilf(right) - left) as usize,
            height: (libm::ceilf(bottom) - top) as usize,
        }
    }

    /// Draw a letter where [`Font::ink`] says: into the first [`Ink::pixels`] bytes
    /// of `out`, 255 for a pixel that is covered. `cells` holds [`Ink::cells`]
    /// numbers and may contain anything. None without room for that.
    pub fn cover(
        &self,
        glyph: u16,
        look: &Look,
        ink: Ink,
        cells: &mut [f32],
        out: &mut [u8],
    ) -> Option<()> {
        let out = out.get_mut(..ink.pixels())?;
        let cells = cells.get_mut(..ink.cells())?;
        if out.is_empty() {
            return Some(());
        }
        cells.fill(0.0);
        let mut map = Map::new(self, look)?;
        (map.x, map.y) = (-ink.left as f32, -ink.top as f32);
        let mut areas = Areas {
            cells,
            width: ink.width,
            height: ink.height,
            start: (0.0, 0.0),
            last: (0.0, 0.0),
        };
        let mut mapped = Mapped {
            map,
            out: &mut areas,
        };
        self.letter(glyph, map.thick, &mut mapped);
        areas.close();
        for (row, cells) in out
            .chunks_exact_mut(ink.width)
            .zip(cells.chunks_exact(ink.width + 1))
        {
            let mut sum = 0.0f32;
            for (pixel, cell) in row.iter_mut().zip(cells) {
                sum += cell;
                *pixel = (sum.abs().min(1.0) * 255.0 + 0.5) as u8;
            }
        }
        Some(())
    }
}

/// From font units to pixels, y pointing down.
#[derive(Clone, Copy)]
struct Map {
    scale: f32,
    slant: f32,
    x: f32,
    y: f32,
    thick: Option<f32>,
}

impl Map {
    fn new(font: &Font, look: &Look) -> Option<Self> {
        (look.size > 0.0 && look.size <= MAX_SIDE).then(|| Self {
            scale: look.size / font.units,
            slant: if look.italic { SLANT } else { 0.0 },
            x: 0.0,
            y: 0.0,
            thick: look.bold.then(|| font.thickness(look.size)),
        })
    }
    fn at(&self, p: (f32, f32)) -> (f32, f32) {
        (
            (p.0 + p.1 * self.slant) * self.scale + self.x,
            self.y - p.1 * self.scale,
        )
    }
}

struct Mapped<'a> {
    map: Map,
    out: &'a mut dyn Outline,
}

impl Outline for Mapped<'_> {
    fn move_to(&mut self, to: (f32, f32)) {
        self.out.move_to(self.map.at(to));
    }
    fn line_to(&mut self, to: (f32, f32)) {
        self.out.line_to(self.map.at(to));
    }
    fn quad_to(&mut self, control: (f32, f32), to: (f32, f32)) {
        self.out.quad_to(self.map.at(control), self.map.at(to));
    }
    fn cubic_to(&mut self, first: (f32, f32), second: (f32, f32), to: (f32, f32)) {
        let map = self.map;
        self.out.cubic_to(map.at(first), map.at(second), map.at(to));
    }
    fn close(&mut self) {
        self.out.close();
    }
}

/// The smallest rectangle around all points: left, top, right, bottom.
struct Reach([f32; 4]);

impl Reach {
    const NONE: Self = Self([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);

    fn add(&mut self, p: (f32, f32)) {
        let r = &mut self.0;
        *r = [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)];
    }
}

impl Outline for Reach {
    fn move_to(&mut self, to: (f32, f32)) {
        self.add(to);
    }
    fn line_to(&mut self, to: (f32, f32)) {
        self.add(to);
    }
    fn quad_to(&mut self, control: (f32, f32), to: (f32, f32)) {
        self.add(control);
        self.add(to);
    }
    fn cubic_to(&mut self, first: (f32, f32), second: (f32, f32), to: (f32, f32)) {
        self.add(first);
        self.add(second);
        self.add(to);
    }
    fn close(&mut self) {}
}

/// Every row has one more cell than pixels. The running sum over the cells of a
/// row is the covered part of each pixel.
struct Areas<'a> {
    cells: &'a mut [f32],
    width: usize,
    height: usize,
    start: (f32, f32),
    last: (f32, f32),
}

impl Areas<'_> {
    fn edge(&mut self, a: (f32, f32), b: (f32, f32)) {
        let (turn, a, b) = match a.1.partial_cmp(&b.1) {
            Some(core::cmp::Ordering::Less) => (1.0, a, b),
            Some(core::cmp::Ordering::Greater) => (-1.0, b, a),
            _ => return,
        };
        let slope = (b.0 - a.0) / (b.1 - a.1);
        let (mut y, bottom) = (a.1.max(0.0), b.1.min(self.height as f32));
        let mut x = a.0 + (y - a.1) * slope;
        let mut row = y as usize;
        while y < bottom {
            let next = bottom.min((row + 1) as f32);
            let to = x + slope * (next - y);
            self.border(row, x, to, (next - y) * turn);
            (x, y) = (to, next);
            row += 1;
        }
    }

    /// Add the area right of an edge that runs from `a` to `b` within a row and is
    /// `height` high there.
    fn border(&mut self, row: usize, a: f32, b: f32, height: f32) {
        let cells = self.cells.chunks_exact_mut(self.width + 1).nth(row);
        let Some(cells) = cells else {
            return;
        };
        let most = self.width as f32;
        let (a, b) = (a.min(b).clamp(0.0, most), a.max(b).clamp(0.0, most));
        let (first, end) = (a as usize, libm::ceilf(b) as usize);
        if end <= first + 1 {
            // Within one pixel.
            let part = height * ((a + b) / 2.0 - first as f32);
            cells[first] += height - part;
            if let Some(next) = cells.get_mut(first + 1) {
                *next += part;
            }
            return;
        }
        // The share of `height` over each pixel, then the area it leaves.
        let slope = height / (b - a);
        let mut carry = 0.0;
        for (x, cell) in cells.iter_mut().enumerate().take(end).skip(first) {
            let (l, r) = (a.max(x as f32), b.min((x + 1) as f32));
            let drop = slope * (r - l);
            let part = drop * ((l + r) / 2.0 - x as f32);
            *cell += carry + drop - part;
            carry = part;
        }
        cells[end] += carry;
    }

    /// Straight pieces for a curve that bends by `bend` pixels.
    fn curve(&mut self, bend: f32, to: (f32, f32), at: impl Fn(f32) -> (f32, f32)) {
        let pieces = libm::ceilf(libm::sqrtf(bend / FLATNESS)).clamp(1.0, MAX_PIECES);
        let mut from = self.last;
        for i in 1..pieces as usize {
            let next = at(i as f32 / pieces);
            self.edge(from, next);
            from = next;
        }
        self.edge(from, to);
        self.last = to;
    }
}

/// How much the middle one of three points is off the line, twice.
fn off(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    libm::hypotf(a.0 - 2.0 * b.0 + c.0, a.1 - 2.0 * b.1 + c.1)
}

impl Outline for Areas<'_> {
    fn move_to(&mut self, to: (f32, f32)) {
        self.close();
        (self.start, self.last) = (to, to);
    }
    fn line_to(&mut self, to: (f32, f32)) {
        self.edge(self.last, to);
        self.last = to;
    }
    fn quad_to(&mut self, b: (f32, f32), c: (f32, f32)) {
        let a = self.last;
        self.curve(off(a, b, c) / 4.0, c, |t| {
            let k = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
            (
                a.0 * k[0] + b.0 * k[1] + c.0 * k[2],
                a.1 * k[0] + b.1 * k[1] + c.1 * k[2],
            )
        });
    }
    fn cubic_to(&mut self, b: (f32, f32), c: (f32, f32), d: (f32, f32)) {
        let a = self.last;
        let bend = off(a, b, c).max(off(b, c, d)) * 0.75;
        self.curve(bend, d, |t| {
            let s = 1.0 - t;
            let k = [s * s * s, 3.0 * t * s * s, 3.0 * t * t * s, t * t * t];
            (
                a.0 * k[0] + b.0 * k[1] + c.0 * k[2] + d.0 * k[3],
                a.1 * k[0] + b.1 * k[1] + c.1 * k[2] + d.1 * k[3],
            )
        });
    }
    fn close(&mut self) {
        if self.last != self.start {
            self.line_to(self.start);
        }
    }
}
