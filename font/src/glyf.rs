//! TrueType outlines: quadratic curves, alone or put together from others.

use crate::data::Data;
use crate::Outline;

/// Components may hold components, but not without end.
const MAX_DEPTH: usize = 6;
/// Points one glyph may cost, a component counting as a hundred. Large CJK
/// glyphs need a few hundred, a damaged file could ask for billions.
const MAX_WORK: usize = 100_000;

#[derive(Clone, Copy)]
pub(crate) struct Glyf<'a> {
    glyf: Data<'a>,
    loca: Data<'a>,
    long: bool,
}

/// `x' = a x + c y + e` and `y' = b x + d y + f`.
#[derive(Clone, Copy)]
struct Place([f32; 6]);

impl Place {
    const HERE: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// First `inner`, then this one.
    fn after(&self, inner: Self) -> Self {
        let [a, b, c, d, e, f] = inner.0;
        let turn = |x: f32, y: f32| {
            let v = &self.0;
            (v[0] * x + v[2] * y, v[1] * x + v[3] * y)
        };
        let (p, q, t) = (turn(a, b), turn(c, d), self.at(e, f));
        Self([p.0, p.1, q.0, q.1, t.0, t.1])
    }
}

impl<'a> Glyf<'a> {
    pub fn new(glyf: Data<'a>, loca: Data<'a>, long: bool) -> Self {
        Self { glyf, loca, long }
    }

    pub fn outline(&self, glyph: u16, out: &mut dyn Outline) {
        let mut work = MAX_WORK;
        // A damaged glyph ends early and keeps what was drawn before.
        let _ = self.draw(glyph, Place::HERE, 0, &mut work, out);
    }

    fn data(&self, glyph: u16) -> Option<Data<'a>> {
        let i = usize::from(glyph);
        let place = |i: usize| {
            if self.long {
                self.loca.u32(4 * i).map(|v| v as usize)
            } else {
                self.loca.u16(2 * i).map(|v| 2 * usize::from(v))
            }
        };
        let (start, end) = (place(i)?, place(i + 1)?);
        self.glyf.part(start, end.checked_sub(start)?)
    }

    fn draw(
        &self,
        glyph: u16,
        place: Place,
        depth: usize,
        work: &mut usize,
        out: &mut dyn Outline,
    ) -> Option<()> {
        let data = self.data(glyph)?;
        if data.0.is_empty() {
            return Some(());
        }
        if let Ok(contours) = usize::try_from(data.i16(0)?) {
            return simple(data, contours, place, work, out);
        }
        if depth == MAX_DEPTH {
            return None;
        }
        let mut at = 10;
        loop {
            *work = work.checked_sub(100)?;
            let part = Component::read(data, &mut at)?;
            // One damaged component does not take the others with it.
            let _ = self.draw(part.glyph, place.after(part.place), depth + 1, work, out);
            if part.last {
                return Some(());
            }
        }
    }
}

struct Component {
    glyph: u16,
    place: Place,
    last: bool,
}

impl Component {
    fn read(data: Data, at: &mut usize) -> Option<Self> {
        let (flags, glyph) = (data.u16(*at)?, data.u16(*at + 2)?);
        *at += 4;
        let has = |bit: u16| flags & bit != 0;
        let (x, y) = if has(1) {
            *at += 4;
            (f32::from(data.i16(*at - 4)?), f32::from(data.i16(*at - 2)?))
        } else {
            *at += 2;
            let byte = |at: usize| data.u8(at).map(|v| f32::from(v as i8));
            (byte(*at - 2)?, byte(*at - 1)?)
        };
        // Numbers of points to match instead of a distance are not supported,
        // current fonts do not use them.
        let (x, y) = if has(2) { (x, y) } else { (0.0, 0.0) };
        let mut scale = || {
            *at += 2;
            data.i16(*at - 2).map(|v| f32::from(v) / 16384.0)
        };
        let [a, b, c, d] = if has(8) {
            let v = scale()?;
            [v, 0.0, 0.0, v]
        } else if has(0x40) {
            [scale()?, 0.0, 0.0, scale()?]
        } else if has(0x80) {
            [scale()?, scale()?, scale()?, scale()?]
        } else {
            [1.0, 0.0, 0.0, 1.0]
        };
        Some(Self {
            glyph,
            place: Place([a, b, c, d, x, y]),
            last: !has(0x20),
        })
    }
}

fn simple(
    data: Data,
    contours: usize,
    place: Place,
    work: &mut usize,
    out: &mut dyn Outline,
) -> Option<()> {
    let Some(last) = contours.checked_sub(1) else {
        return Some(());
    };
    let end = |i: usize| data.u16(10 + 2 * i).map(|v| usize::from(v) + 1);
    let count = end(last)?;
    *work = work.checked_sub(count)?;
    let hints = usize::from(data.u16(10 + 2 * contours)?);
    let mut points = Points::new(data, 12 + 2 * contours + hints, count)?;
    let mut start = 0;
    for i in 0..contours {
        let end = end(i)?.min(count);
        contour(&mut points, end.checked_sub(start)?, place, out)?;
        start = end;
    }
    Some(())
}

/// Draw one closed contour of `count` points. Between two curve points in a
/// row lies a hidden corner in the middle.
fn contour(points: &mut Points, count: usize, place: Place, out: &mut dyn Outline) -> Option<()> {
    let middle = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let mut start = None;
    // A curve point before the first corner. It ends the contour.
    let mut lead: Option<(f32, f32)> = None;
    let mut control: Option<(f32, f32)> = None;
    for _ in 0..count {
        let (x, y, on) = points.next()?;
        let p = place.at(x, y);
        if start.is_none() {
            let from = match (on, lead) {
                (true, _) => p,
                (false, Some(before)) => {
                    control = Some(p);
                    middle(before, p)
                }
                (false, None) => {
                    lead = Some(p);
                    continue;
                }
            };
            out.move_to(from);
            start = Some(from);
        } else if on {
            match control.take() {
                Some(c) => out.quad_to(c, p),
                None => out.line_to(p),
            }
        } else if let Some(c) = control.replace(p) {
            out.quad_to(c, middle(c, p));
        }
    }
    let Some(start) = start else {
        return Some(());
    };
    if let Some(p) = lead {
        if let Some(c) = control.replace(p) {
            out.quad_to(c, middle(c, p));
        }
    }
    if let Some(c) = control {
        out.quad_to(c, start);
    }
    out.close();
    Some(())
}

/// Reads the three packed lists of a simple glyph side by side.
struct Points<'a> {
    data: Data<'a>,
    flags: usize,
    xs: usize,
    ys: usize,
    flag: u8,
    repeat: u8,
    x: i32,
    y: i32,
}

impl<'a> Points<'a> {
    fn new(data: Data<'a>, flags: usize, count: usize) -> Option<Self> {
        // The flags tell how long they and the x list are.
        let (mut at, mut left, mut size) = (flags, count, 0);
        while left > 0 {
            let flag = data.u8(at)?;
            at += 1;
            let mut times = 1;
            if flag & 8 != 0 {
                times += usize::from(data.u8(at)?);
                at += 1;
            }
            let times = times.min(left);
            left -= times;
            size += times * width(flag, 2, 16);
        }
        Some(Self {
            data,
            flags,
            xs: at,
            ys: at + size,
            flag: 0,
            repeat: 0,
            x: 0,
            y: 0,
        })
    }

    /// Position of the next point and whether it lies on the outline.
    fn next(&mut self) -> Option<(f32, f32, bool)> {
        if self.repeat > 0 {
            self.repeat -= 1;
        } else {
            self.flag = self.data.u8(self.flags)?;
            self.flags += 1;
            if self.flag & 8 != 0 {
                self.repeat = self.data.u8(self.flags)?;
                self.flags += 1;
            }
        }
        // At most 65536 steps of 32768 each fit an i32.
        self.x = self.x.wrapping_add(self.delta(self.xs, 2, 16)?);
        self.y = self.y.wrapping_add(self.delta(self.ys, 4, 32)?);
        self.xs += width(self.flag, 2, 16);
        self.ys += width(self.flag, 4, 32);
        Some((self.x as f32, self.y as f32, self.flag & 1 != 0))
    }

    fn delta(&self, at: usize, short: u8, same: u8) -> Option<i32> {
        match width(self.flag, short, same) {
            0 => Some(0),
            1 => {
                let v = i32::from(self.data.u8(at)?);
                Some(if self.flag & same != 0 { v } else { -v })
            }
            _ => self.data.i16(at).map(i32::from),
        }
    }
}

/// Bytes a coordinate takes: one when short, none when it repeats, else two.
fn width(flag: u8, short: u8, same: u8) -> usize {
    match (flag & short != 0, flag & same != 0) {
        (true, _) => 1,
        (false, true) => 0,
        (false, false) => 2,
    }
}
