//! The drawing itself: pixels, strokes, undo and file formats. It knows no
//! window and no system, so its tests are ordinary ones.
use alloc::{collections::VecDeque, vec, vec::Vec};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use osaiku_image::{encode_png::Encoder, Bytes, Decoder, Error, Rows};

/// The safety copy of the largest drawing has to fit into the private data.
pub const MAX_SIDE: u32 = 2048;
pub const WHITE: u32 = 0xffff_ffff;
/// What the steps of undo may hold together, and how many there are at most. A
/// view refuses a list of more than a million pixels.
const MAX_HISTORY: usize = 16 << 20;
const MAX_STEPS: usize = 1_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Area {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}
/// The lines of the drawing, in the order in which they were painted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct History {
    /// They are too old to be undone.
    pub fixed: u32,
    /// They can be undone.
    pub done: u32,
    /// They were undone and can come back.
    pub undone: u32,
}
/// A part of the drawing as it was before a change, or before that was undone.
struct Step {
    area: Area,
    pixels: Vec<u32>,
}
/// A line that is being drawn. It is painted anew from `before`, so that crossing
/// itself does not make its soft edge any darker.
struct Stroke {
    before: Vec<u32>,
    /// How much of each pixel it covers, of 255.
    cover: Vec<u8>,
    area: Area,
    last: (i32, i32),
    color: u32,
    size: u32,
}
pub struct Painting {
    width: u32,
    height: u32,
    /// Opaque, `0xffRRGGBB`.
    pixels: Vec<u32>,
    stroke: Option<Stroke>,
    done: VecDeque<Step>,
    undone: Vec<Step>,
    fixed: u32,
    /// Another number after every change.
    pub revision: u64,
}
impl Painting {
    pub fn new(width: u32, height: u32) -> Self {
        Self::of(width, height, vec![WHITE; (width * height) as usize])
    }
    fn of(width: u32, height: u32, pixels: Vec<u32>) -> Self {
        Self {
            width,
            height,
            pixels,
            stroke: None,
            done: VecDeque::new(),
            undone: Vec::new(),
            fixed: 0,
            revision: 0,
        }
    }
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn history(&self) -> History {
        History {
            fixed: self.fixed,
            done: self.done.len() as u32,
            undone: self.undone.len() as u32,
        }
    }

    pub fn press(&mut self, at: (i32, i32), color: u32, size: u32) {
        self.release();
        self.stroke = Some(Stroke {
            before: self.pixels.clone(),
            cover: vec![0; self.pixels.len()],
            area: Area::default(),
            last: at,
            color,
            size,
        });
        self.line_to(at);
    }
    pub fn line_to(&mut self, to: (i32, i32)) {
        let Some(stroke) = &mut self.stroke else {
            return;
        };
        let from = core::mem::replace(&mut stroke.last, to);
        let reach = stroke.size as i32 / 2 + 1;
        let side = |a: i32, b: i32, max: u32| {
            let clamp = |v: i32| v.clamp(0, max as i32) as u32;
            (clamp(a.min(b) - reach), clamp(a.max(b) + reach + 1))
        };
        let (left, right) = side(from.0, to.0, self.width);
        let (top, bottom) = side(from.1, to.1, self.height);
        let mut changed = false;
        for y in top..bottom {
            for x in left..right {
                let i = (y * self.width + x) as usize;
                let cover = cover(from, to, (x as i32, y as i32), stroke.size);
                if cover > stroke.cover[i] {
                    stroke.cover[i] = cover;
                    let pixel = mix(stroke.before[i], stroke.color, cover);
                    changed |= pixel != self.pixels[i];
                    self.pixels[i] = pixel;
                }
            }
        }
        // Keep the last pointer position even when a drag starts outside
        // the drawing. Only pixels that changed count towards undo and save.
        if !changed {
            return;
        }
        stroke.area = stroke.area.with(Area {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        });
        self.revision += 1;
    }
    /// The line is finished and becomes one step of undo.
    pub fn release(&mut self) {
        if let Some(stroke) = self.stroke.take() {
            if stroke.area.width != 0 && stroke.area.height != 0 {
                let pixels = copy(&stroke.before, self.width, stroke.area);
                self.remember(Step {
                    area: stroke.area,
                    pixels,
                });
            }
        }
    }
    /// The line does not count, for instance because the window lost the pointer.
    pub fn cancel(&mut self) {
        if let Some(stroke) = self.stroke.take() {
            if stroke.area.width != 0 {
                self.pixels = stroke.before;
                self.revision += 1;
            }
        }
    }
    fn remember(&mut self, step: Step) {
        self.undone.clear();
        self.done.push_back(step);
        let held = |steps: &VecDeque<Step>| steps.iter().map(|s| 4 * s.pixels.len()).sum::<usize>();
        // The last one stays, however large it is.
        while self.done.len() > 1 && (self.done.len() > MAX_STEPS || held(&self.done) > MAX_HISTORY)
        {
            self.done.pop_front();
            self.fixed += 1;
        }
    }
    pub fn undo(&mut self) {
        self.release();
        if let Some(step) = self.done.pop_back() {
            let step = self.swap(step);
            self.undone.push(step);
        }
    }
    pub fn redo(&mut self) {
        self.release();
        if let Some(step) = self.undone.pop() {
            let step = self.swap(step);
            self.done.push_back(step);
        }
    }
    /// The drawing as it was after so many lines, counted from the first.
    pub fn go_to(&mut self, line: u32) {
        while self.fixed + (self.done.len() as u32) > line && !self.done.is_empty() {
            self.undo();
        }
        while self.fixed + (self.done.len() as u32) < line && !self.undone.is_empty() {
            self.redo();
        }
    }
    fn swap(&mut self, step: Step) -> Step {
        let Step { area, pixels } = step;
        let now = copy(&self.pixels, self.width, area);
        for (y, row) in (area.y..).zip(pixels.chunks_exact(area.width as usize)) {
            let start = (y * self.width + area.x) as usize;
            self.pixels[start..start + row.len()].copy_from_slice(row);
        }
        self.revision += 1;
        Step { area, pixels: now }
    }

    /// The whole drawing in at most `room` pixels: every `shrink` x `shrink` of
    /// its pixels become one. `out` gives its memory.
    pub fn draw(&self, room: (u32, u32), mut out: Vec<u32>) -> Frame {
        let shrink = |length: u32, room: u32| length.div_ceil(room.max(1));
        let shrink = shrink(self.width, room.0)
            .max(shrink(self.height, room.1))
            .max(1);
        let (width, height) = (self.width.div_ceil(shrink), self.height.div_ceil(shrink));
        out.clear();
        if shrink == 1 {
            out.extend_from_slice(&self.pixels);
        } else {
            for y in 0..height {
                for x in 0..width {
                    let mut sum = [0; 3];
                    let rows = shrink.min(self.height - y * shrink);
                    let columns = shrink.min(self.width - x * shrink);
                    for row in 0..rows {
                        let start = ((y * shrink + row) * self.width + x * shrink) as usize;
                        for pixel in &self.pixels[start..start + columns as usize] {
                            let [b, g, r, _] = pixel.to_le_bytes();
                            sum = [
                                sum[0] + u32::from(b),
                                sum[1] + u32::from(g),
                                sum[2] + u32::from(r),
                            ];
                        }
                    }
                    let [b, g, r] = sum.map(|sum| (sum / (rows * columns)) as u8);
                    out.push(u32::from_le_bytes([b, g, r, 0xff]));
                }
            }
        }
        Frame {
            width: width as u16,
            height: height as u16,
            shrink,
            pixels: out,
        }
    }

    pub fn to_png(&self) -> Vec<u8> {
        let mut scratch = vec![0; 6 + 3 * self.width as usize];
        let mut file = Vec::new();
        let mut encoder =
            Encoder::new(self.width, self.height, false, &mut scratch).expect("a size in range");
        file.reserve_exact(encoder.file_len() as usize);
        let fill = |y: usize, row: &mut [u8]| {
            let pixels = &self.pixels[y * self.width as usize..][..self.width as usize];
            for (out, pixel) in row.chunks_exact_mut(3).zip(pixels) {
                let [b, g, r, _] = pixel.to_le_bytes();
                out.copy_from_slice(&[r, g, b]);
            }
        };
        let written = encoder.write(fill, |part| {
            file.extend_from_slice(part);
            Ok::<_, core::convert::Infallible>(())
        });
        let Ok(()) = written;
        file
    }
    /// A PNG, JPEG or BMP file. [`Error::Size`] when it is larger than
    /// [`MAX_SIDE`].
    pub fn from_file(bytes: &[u8]) -> Result<Self, Error> {
        let mut rows = Reading(Self::of(0, 0, Vec::new()));
        decode(&mut Bytes::new(bytes), &mut rows)?;
        Ok(rows.0)
    }

    /// The pixels as they are, for the safety copy.
    pub fn to_copy(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(8 + 4 * self.pixels.len());
        for value in [self.width, self.height].iter().chain(&self.pixels) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }
    pub fn from_copy(bytes: &[u8]) -> Option<Self> {
        let mut values = bytes
            .chunks_exact(4)
            .map(|v| u32::from_le_bytes(v.try_into().expect("four bytes")));
        let (width, height) = (values.next()?, values.next()?);
        let fits = |side| (1..=MAX_SIDE).contains(&side);
        let pixels: Vec<u32> = values.map(|pixel| pixel | 0xff00_0000).collect();
        (fits(width) && fits(height) && pixels.len() == (width * height) as usize)
            .then(|| Self::of(width, height, pixels))
    }
}

/// What the window shows of the drawing.
#[derive(Default)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub shrink: u32,
    pub pixels: Vec<u32>,
}

impl Area {
    fn with(self, other: Self) -> Self {
        if self.width == 0 || self.height == 0 {
            return other;
        }
        if other.width == 0 || other.height == 0 {
            return self;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }
}
fn copy(pixels: &[u32], width: u32, area: Area) -> Vec<u32> {
    let mut out = Vec::with_capacity((area.width * area.height) as usize);
    for y in area.y..area.y + area.height {
        let start = (y * width + area.x) as usize;
        out.extend_from_slice(&pixels[start..start + area.width as usize]);
    }
    out
}
fn mix(below: u32, above: u32, cover: u8) -> u32 {
    let (cover, below, above) = (u32::from(cover), below.to_le_bytes(), above.to_le_bytes());
    let channel = |i: usize| {
        let sum = u32::from(below[i]) * (255 - cover) + u32::from(above[i]) * cover;
        ((sum + 127) / 255) as u8
    };
    u32::from_le_bytes([channel(0), channel(1), channel(2), 0xff])
}
/// How much of the pixel a round brush covers on its way from `a` to `b`, in
/// whole numbers: `core` has no square root for others.
fn cover(a: (i32, i32), b: (i32, i32), at: (i32, i32), size: u32) -> u8 {
    /// Parts of a pixel.
    const FINE: i64 = 16;
    let (dx, dy) = (i64::from(b.0 - a.0), i64::from(b.1 - a.1));
    let (px, py) = (i64::from(at.0 - a.0), i64::from(at.1 - a.1));
    let length = dx * dx + dy * dy;
    // The nearest place on the way, as a part of its length.
    let along = (px * dx + py * dy).clamp(0, length);
    let far = |p: i64, d: i64| p * FINE - (along * d * FINE).checked_div(length).unwrap_or(0);
    let (x, y) = (far(px, dx), far(py, dy));
    let distance = (x * x + y * y).unsigned_abs().isqrt() as i64;
    let inside = i64::from(size) * FINE / 2 + FINE / 2 - distance;
    (inside.clamp(0, FINE) * 255 / FINE) as u8
}

struct Reading(Painting);
impl Rows for Reading {
    fn begin(&mut self, width: u32, height: u32) -> Result<(), Error> {
        if width > MAX_SIDE || height > MAX_SIDE {
            return Err(Error::Size);
        }
        let count = (width * height) as usize;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(count).map_err(|_| Error::Sink)?;
        pixels.resize(count, WHITE);
        self.0 = Painting::of(width, height, pixels);
        Ok(())
    }
    fn row(&mut self, y: u32, pixels: &[u32]) -> Result<(), Error> {
        let start = (y * self.0.width) as usize;
        let out = &mut self.0.pixels[start..start + pixels.len()];
        for (out, pixel) in out.iter_mut().zip(pixels) {
            *out = pixel | 0xff00_0000;
        }
        Ok(())
    }
}
/// A decoder has about 2 MB of working memory, far more than a stack, so it is a
/// static. One worker uses it; a second one would be told to come back.
fn decode(source: &mut Bytes<'_>, rows: &mut impl Rows) -> Result<(), Error> {
    struct Room(AtomicBool, UnsafeCell<Decoder>);
    // SAFETY: whoever sets the flag has the decoder alone until it is cleared.
    unsafe impl Sync for Room {}
    static ROOM: Room = Room(AtomicBool::new(false), UnsafeCell::new(Decoder::EMPTY));
    if ROOM.0.swap(true, Ordering::Acquire) {
        return Err(Error::Read);
    }
    // SAFETY: see above.
    let decoder = unsafe { &mut *ROOM.1.get() };
    // Clear parts of a PNG become white.
    let result = decoder.decode(source, rows, WHITE & 0xff_ffff);
    ROOM.0.store(false, Ordering::Release);
    result.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: u32 = 0xffff_0000;
    fn dot(painting: &mut Painting, at: (i32, i32)) {
        painting.press(at, RED, 9);
        painting.release();
    }
    fn history(painting: &Painting) -> (u32, u32, u32) {
        let History {
            fixed,
            done,
            undone,
        } = painting.history();
        (fixed, done, undone)
    }
    #[test]
    fn every_line_that_is_remembered_can_be_gone_back_to() {
        let mut painting = Painting::new(64, 48);
        let lines = MAX_STEPS as u32 + 2;
        for i in 0..lines as i32 {
            // Paint over a previous pass in a different colour.
            let color = if (i / 192) % 2 == 0 { RED } else { WHITE };
            painting.press((i % 64, i % 48), color, 1);
            painting.release();
        }
        assert_eq!(history(&painting), (2, lines - 2, 0));
        let last = painting.pixels.clone();
        painting.go_to(5);
        assert_eq!(history(&painting), (2, 3, lines - 5));
        assert_eq!(painting.pixels[30 * 64 + 30], WHITE);
        painting.go_to(0);
        assert_eq!(history(&painting), (2, 0, lines - 2));
        painting.go_to(u32::MAX);
        assert!(painting.pixels == last);
    }
    #[test]
    fn a_stroke_is_one_step_and_its_overlap_no_darker() {
        let mut painting = Painting::new(64, 48);
        painting.press((10, 10), RED, 9);
        painting.line_to((40, 10));
        let once = painting.pixels.clone();
        painting.line_to((10, 10));
        assert!(painting.pixels == once);
        painting.release();
        assert_eq!(painting.pixels[10 * 64 + 25], RED);
        painting.undo();
        assert!(painting.pixels.iter().all(|p| *p == WHITE));
        assert_eq!(history(&painting), (0, 0, 1));
        painting.redo();
        assert!(painting.pixels == once);
        painting.press((30, 30), RED, 9);
        painting.cancel();
        assert!(painting.pixels == once);
    }
    #[test]
    fn a_new_stroke_ends_redo_and_the_edge_of_the_drawing_cuts() {
        let mut painting = Painting::new(64, 48);
        dot(&mut painting, (0, 0));
        dot(&mut painting, (500, -300));
        assert_eq!(painting.done.len(), 1, "nothing was painted there");
        painting.undo();
        dot(&mut painting, (63, 47));
        assert_eq!(history(&painting), (0, 1, 0));
        assert_eq!(painting.pixels[64 * 48 - 1], RED);
    }
    #[test]
    fn both_formats_give_the_same_drawing_back() {
        let mut painting = Painting::new(70, 33);
        dot(&mut painting, (20, 20));
        let file = Painting::from_file(&painting.to_png()).unwrap();
        assert!(file.size() == (70, 33) && file.pixels == painting.pixels);
        let bytes = painting.to_copy();
        assert!(Painting::from_copy(&bytes).unwrap().pixels == painting.pixels);
        assert!(Painting::from_copy(&bytes[..bytes.len() - 4]).is_none());
        assert!(Painting::from_copy(&[]).is_none());
        assert_eq!(
            Painting::from_file(b"no picture").err(),
            Some(Error::Format)
        );
    }
    #[test]
    fn partial_blocks_keep_the_edges_and_their_own_weight() {
        for (w, h) in [(1, 2048), (2048, 1), (101, 101)] {
            let mut painting = Painting::new(w, h);
            *painting.pixels.last_mut().unwrap() = RED;
            let frame = painting.draw((60, 60), Vec::new());
            assert!(frame.width > 0 && frame.height > 0);
            let last = *frame.pixels.last().unwrap();
            assert_ne!(last, WHITE);
            if w == 101 {
                assert_eq!(last, RED);
            }
        }
    }

    #[test]
    fn unchanged_pixels_do_not_start_history_or_dirty_the_document() {
        let mut painting = Painting::new(10, 10);
        dot(&mut painting, (-20, 2));
        painting.press((5, 5), WHITE, 3);
        painting.release();
        painting.press((-8, 2), RED, 1);
        assert_eq!((painting.revision, painting.history().done), (0, 0));
        painting.line_to((3, 2));
        painting.release();
        assert_eq!((painting.revision, painting.history().done), (1, 1));
        assert_eq!(painting.pixels[20], RED);
    }

    #[test]
    fn a_large_drawing_is_shown_smaller() {
        let mut painting = Painting::new(200, 100);
        painting.press((100, 50), RED, 60);
        let frame = painting.draw((90, 90), Vec::new());
        assert_eq!((frame.width, frame.height, frame.shrink), (67, 34, 3));
        assert_eq!(frame.pixels[16 * 67 + 33], RED);
        let frame = painting.draw((500, 500), frame.pixels);
        assert_eq!((frame.width, frame.shrink), (200, 1));
    }
}
