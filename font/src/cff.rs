//! PostScript outlines in OpenType fonts, from Adobe Technical Notes 5176 (the
//! Compact Font Format) and 5177 (Type 2 charstrings). Hints are skipped.
//! Arithmetic operators and accents built by `endchar`, both long out of use,
//! end a glyph early.

use crate::data::{search, Data};
use crate::Outline;

/// Subroutine calls within calls, the limit of the specification.
const MAX_DEPTH: usize = 10;
/// Numbers and operators one glyph may take.
const MAX_WORK: usize = 100_000;
const MAX_STACK: usize = 48;

/// A list of byte strings.
#[derive(Clone, Copy, Default)]
struct Index<'a> {
    /// From the first offset on.
    data: Data<'a>,
    count: usize,
    size: usize,
}

impl<'a> Index<'a> {
    /// The list at `at` and the position after it.
    fn read(file: Data<'a>, at: usize) -> Option<(Self, usize)> {
        let count = usize::from(file.u16(at)?);
        if count == 0 {
            return Some((Self::default(), at + 2));
        }
        let size = usize::from(file.u8(at + 2)?);
        if !(1..=4).contains(&size) {
            return None;
        }
        let out = Self {
            data: file.from(at + 3)?,
            count,
            size,
        };
        let end = (at + 3).checked_add(out.place(count)?)?;
        Some((out, end))
    }

    /// Where entry `i` starts, counted from the first offset.
    fn place(&self, i: usize) -> Option<usize> {
        let at = i * self.size;
        let bytes = self.data.part(at, self.size)?.0;
        let offset = bytes.iter().fold(0, |v, b| v << 8 | usize::from(*b));
        // Offsets count from the byte before the data.
        ((self.count + 1) * self.size).checked_add(offset.checked_sub(1)?)
    }

    fn get(&self, i: usize) -> Option<Data<'a>> {
        (i < self.count).then_some(())?;
        let (start, end) = (self.place(i)?, self.place(i + 1)?);
        self.data.part(start, end.checked_sub(start)?)
    }

    /// Subroutines are called by a number around zero.
    fn routine(&self, number: f32) -> Option<Data<'a>> {
        let bias = match self.count {
            0..=1239 => 107,
            1240..=33899 => 1131,
            _ => 32768,
        };
        self.get(usize::try_from(number as i32 + bias).ok()?)
    }
}

/// The last one or two whole numbers before an operator of a dictionary.
/// Operators of two bytes are written as 0x0c00 and the second byte.
fn entry(dict: Data, wanted: u16) -> Option<[usize; 2]> {
    let mut last = [0i64; 2];
    let mut at = 0;
    loop {
        let b = dict.u8(at)?;
        at += 1;
        let value = match b {
            0..=21 => {
                let mut op = u16::from(b);
                if b == 12 {
                    op = 0x0c00 | u16::from(dict.u8(at)?);
                    at += 1;
                }
                if op == wanted {
                    let whole = |v: i64| usize::try_from(v).ok();
                    return Some([whole(last[0])?, whole(last[1])?]);
                }
                last = [0; 2];
                continue;
            }
            28 => {
                at += 2;
                i64::from(dict.i16(at - 2)?)
            }
            29 => {
                at += 4;
                i64::from(dict.u32(at - 4)? as i32)
            }
            30 => {
                // A decimal fraction, no entry used here is one.
                while dict.u8(at)? & 15 != 15 {
                    at += 1;
                }
                at += 1;
                0
            }
            32..=246 => i64::from(b) - 139,
            247..=254 => {
                at += 1;
                i64::from(pair(b, dict.u8(at - 1)?))
            }
            _ => return None,
        };
        last = [last[1], value];
    }
}

/// A number stored in two bytes.
fn pair(a: u8, b: u8) -> i32 {
    let (a, b) = (i32::from(a), i32::from(b));
    if a < 251 {
        (a - 247) * 256 + b + 108
    } else {
        -(a - 251) * 256 - b - 108
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Cff<'a> {
    file: Data<'a>,
    glyphs: Index<'a>,
    globals: Index<'a>,
    locals: Index<'a>,
    /// Large fonts have several parts with their own subroutines.
    parts: Index<'a>,
    select: Data<'a>,
}

impl<'a> Cff<'a> {
    pub fn new(file: Data<'a>) -> Option<Self> {
        let (_, at) = Index::read(file, usize::from(file.u8(2)?))?;
        let (tops, at) = Index::read(file, at)?;
        let (_, at) = Index::read(file, at)?;
        let (globals, _) = Index::read(file, at)?;
        let top = tops.get(0)?;
        let place = |op: u16| entry(top, op).map(|v| v[1]);
        let parts = place(0x0c24).and_then(|at| Index::read(file, at));
        Some(Self {
            file,
            glyphs: Index::read(file, place(17)?)?.0,
            globals,
            locals: routines(file, top).unwrap_or_default(),
            parts: parts.map(|p| p.0).unwrap_or_default(),
            select: place(0x0c25)
                .and_then(|at| file.from(at))
                .unwrap_or_default(),
        })
    }

    pub fn outline(&self, glyph: u16, out: &mut dyn Outline) {
        let Some(code) = self.glyphs.get(usize::from(glyph)) else {
            return;
        };
        let mut run = Run {
            globals: self.globals,
            locals: self.locals_of(glyph),
            stack: [0.0; MAX_STACK],
            used: 0,
            hints: 0,
            work: MAX_WORK,
            at: (0.0, 0.0),
            open: false,
            out,
        };
        // A damaged glyph keeps what was drawn before the damage.
        let _ = run.execute(code, 0);
        run.close();
    }

    fn locals_of(&self, glyph: u16) -> Index<'a> {
        if self.parts.count == 0 {
            return self.locals;
        }
        let part = part_of(self.select, glyph).and_then(|i| self.parts.get(i));
        part.and_then(|dict| routines(self.file, dict))
            .unwrap_or_default()
    }
}

/// The local subroutines that a font dictionary leads to.
fn routines<'a>(file: Data<'a>, dict: Data<'a>) -> Option<Index<'a>> {
    let [size, start] = entry(dict, 18)?;
    let [_, offset] = entry(file.part(start, size)?, 19)?;
    Some(Index::read(file, start.checked_add(offset)?)?.0)
}

fn part_of(select: Data, glyph: u16) -> Option<usize> {
    if select.u8(0)? == 0 {
        return select.u8(1 + usize::from(glyph)).map(usize::from);
    }
    // Ranges with their first glyph. Find the first range after this glyph.
    let count = usize::from(select.u16(1)?);
    let key = glyph.checked_add(1)?;
    let after = search(count, key, |i| select.u16(3 + 3 * i)).unwrap_or(count);
    select.u8(5 + 3 * after.checked_sub(1)?).map(usize::from)
}

type Point = (f32, f32);

/// The charstring machine.
struct Run<'a, 'o> {
    globals: Index<'a>,
    locals: Index<'a>,
    stack: [f32; MAX_STACK],
    used: usize,
    hints: usize,
    work: usize,
    at: Point,
    open: bool,
    out: &'o mut dyn Outline,
}

impl<'a> Run<'a, '_> {
    fn push(&mut self, v: f32) -> Option<()> {
        *self.stack.get_mut(self.used)? = v;
        self.used += 1;
        Some(())
    }

    fn pop(&mut self) -> Option<f32> {
        self.used = self.used.checked_sub(1)?;
        Some(self.stack[self.used])
    }

    fn close(&mut self) {
        if core::mem::take(&mut self.open) {
            self.out.close();
        }
    }

    /// Run a charstring. Some(true) when the glyph is finished, None when it
    /// is damaged.
    fn execute(&mut self, code: Data<'a>, depth: usize) -> Option<bool> {
        let mut at = 0;
        while let Some(b) = code.u8(at) {
            self.work = self.work.checked_sub(1)?;
            at += 1;
            match b {
                28 => {
                    self.push(f32::from(code.i16(at)?))?;
                    at += 2;
                }
                32..=246 => self.push(f32::from(b) - 139.0)?,
                247..=254 => {
                    self.push(pair(b, code.u8(at)?) as f32)?;
                    at += 1;
                }
                255 => {
                    self.push(code.u32(at)? as i32 as f32 / 65536.0)?;
                    at += 4;
                }
                10 | 29 => {
                    let list = if b == 10 { self.locals } else { self.globals };
                    let number = self.pop()?;
                    if depth == MAX_DEPTH {
                        return None;
                    }
                    if self.execute(list.routine(number)?, depth + 1)? {
                        return Some(true);
                    }
                }
                11 => return Some(false),
                14 => return Some(true),
                1 | 3 | 18 | 23 => self.hint(),
                19 | 20 => {
                    // One bit per hint follows.
                    self.hint();
                    at += self.hints.div_ceil(8);
                }
                12 => {
                    self.flex(code.u8(at)?)?;
                    at += 1;
                    self.used = 0;
                }
                _ => {
                    self.draw(b)?;
                    self.used = 0;
                }
            }
        }
        Some(false)
    }

    fn hint(&mut self) {
        self.hints += self.used / 2;
        self.used = 0;
    }

    /// The last `N` operands. An extra first one may be the glyph's width.
    fn last<const N: usize>(&self) -> Option<[f32; N]> {
        let from = self.used.checked_sub(N)?;
        self.stack[from..self.used].try_into().ok()
    }

    fn start(&mut self, dx: f32, dy: f32) {
        self.close();
        self.at = (self.at.0 + dx, self.at.1 + dy);
        self.out.move_to(self.at);
        self.open = true;
    }

    fn line(&mut self, dx: f32, dy: f32) {
        self.at = (self.at.0 + dx, self.at.1 + dy);
        self.out.line_to(self.at);
    }

    /// A curve given by three steps from point to point.
    fn curve(&mut self, d: [f32; 6]) {
        let a = (self.at.0 + d[0], self.at.1 + d[1]);
        let b = (a.0 + d[2], a.1 + d[3]);
        self.at = (b.0 + d[4], b.1 + d[5]);
        self.out.cubic_to(a, b, self.at);
    }

    fn draw(&mut self, op: u8) -> Option<()> {
        // Drawing copies the operands, the stack starts empty afterwards.
        let stack = self.stack;
        let args = &stack[..self.used];
        match op {
            21 => {
                let [dx, dy] = self.last()?;
                self.start(dx, dy);
                return Some(());
            }
            22 => {
                let [dx] = self.last()?;
                self.start(dx, 0.0);
                return Some(());
            }
            4 => {
                let [dy] = self.last()?;
                self.start(0.0, dy);
                return Some(());
            }
            _ => {}
        }
        // Every contour begins with a move.
        self.open.then_some(())?;
        match op {
            5 => self.lines(args),
            6 | 7 => {
                for (i, &d) in args.iter().enumerate() {
                    if (op == 6) == (i % 2 == 0) {
                        self.line(d, 0.0);
                    } else {
                        self.line(0.0, d);
                    }
                }
            }
            8 => self.curves(args),
            24 => {
                let (curves, line) = args.split_at(args.len().checked_sub(2)?);
                self.curves(curves);
                self.lines(line);
            }
            25 => {
                let (lines, curve) = args.split_at(args.len().checked_sub(6)?);
                self.lines(lines);
                self.curves(curve);
            }
            26 | 27 => {
                // Mostly along one axis. An odd operand steps along the other.
                let odd = args.len() % 4;
                let mut side = if odd == 0 { 0.0 } else { args[0] };
                for d in args[odd.min(1)..].chunks_exact(4) {
                    if op == 26 {
                        self.curve([side, d[0], d[1], d[2], 0.0, d[3]]);
                    } else {
                        self.curve([d[0], side, d[1], d[2], d[3], 0.0]);
                    }
                    side = 0.0;
                }
            }
            30 | 31 => self.turns(args, op == 31),
            _ => return None,
        }
        Some(())
    }

    fn lines(&mut self, args: &[f32]) {
        for d in args.chunks_exact(2) {
            self.line(d[0], d[1]);
        }
    }

    fn curves(&mut self, args: &[f32]) {
        for d in args.chunks_exact(6) {
            self.curve([d[0], d[1], d[2], d[3], d[4], d[5]]);
        }
    }

    /// Curves that start along one axis and end along the other, in turn.
    fn turns(&mut self, args: &[f32], mut level: bool) {
        let count = args.len() / 4;
        for (i, d) in args.chunks_exact(4).enumerate() {
            let rest = if i + 1 == count && args.len() % 4 == 1 {
                args[args.len() - 1]
            } else {
                0.0
            };
            if level {
                self.curve([d[0], 0.0, d[1], d[2], rest, d[3]]);
            } else {
                self.curve([0.0, d[0], d[1], d[2], d[3], rest]);
            }
            level = !level;
        }
    }

    /// Two curves that a small size would draw as a straight line.
    fn flex(&mut self, op: u8) -> Option<()> {
        self.open.then_some(())?;
        match op {
            34 => {
                let [a, b, c, d, e, f, g] = self.last()?;
                self.curve([a, 0.0, b, c, d, 0.0]);
                self.curve([e, 0.0, f, -c, g, 0.0]);
            }
            35 => {
                let d: [f32; 13] = self.last()?;
                self.curves(&d[..12]);
            }
            36 => {
                let [a, b, c, d, e, f, g, h, i] = self.last()?;
                self.curve([a, b, c, d, e, 0.0]);
                self.curve([f, 0.0, g, h, i, -(b + d + h)]);
            }
            37 => {
                let d: [f32; 11] = self.last()?;
                let x: f32 = d[..10].iter().step_by(2).sum();
                let y: f32 = d[1..10].iter().step_by(2).sum();
                let (dx, dy) = if x.abs() > y.abs() {
                    (d[10], -y)
                } else {
                    (-x, d[10])
                };
                self.curves(&d[..6]);
                self.curve([d[6], d[7], d[8], d[9], dx, dy]);
            }
            _ => return None,
        }
        Some(())
    }
}
