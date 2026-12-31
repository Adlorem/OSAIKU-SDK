//! A whole text in a picture that the program draws itself: broken into lines, with
//! different letters in it, and with the places of its caret and its selection. The
//! controls of a window do all of this themselves.
//!
//! [`Layout`] says where every letter stands. It only has to know how wide they are, which
//! is [`Measure`]. [`Letters`] does that for the letters of the system and for the fonts of
//! the computer, and draws them. A program with letters of its own measures them itself.
//!
//! ```
//! use osaiku_program::text::{Face, Layout, Letters, Picture, Side};
//!
//! let mut letters = Letters::default();
//! let (title, body) = (Face::system(18), Face::system(16));
//! let text = "Trip\nA text that is longer than the picture is wide";
//! let layout = Layout::new(&mut letters, text, &[(0, title), (5, body)], 200.0, Side::Left);
//! let height = layout.size().1 as usize + 1;
//! let mut pixels = vec![0xffff_ffff; 200 * height];
//! let mut picture = Picture { pixels: &mut pixels, width: 200 };
//! letters.draw(&mut picture, (0.0, 0.0), &layout, |_| 0xff20_2020);
//! // Where a press at this place puts the caret, and where that stands.
//! let byte = layout.at((60.0, 40.0));
//! let caret = layout.caret(byte);
//! # assert!(byte > 5 && caret.y > 10.0 && pixels.iter().any(|p| *p != 0xffff_ffff));
//! ```
use alloc::{collections::BTreeMap, vec, vec::Vec};
use core::ops::Range;
use osaiku_font::{Font, Ink, Look};
use osaiku_runtime::{
    fonts::{self, Catalogue, Entry},
    image_buffer::ImageBuffer,
};
use osaiku_ui::{font::ui_text_glyph, text_atlas::UI_TEXT_SIZES};

/// Spaces from one stop of a tab to the next.
const TAB: f32 = 4.0;

/// Pixels from the foot of the letters to the top and to the bottom of their line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Height {
    pub above: f32,
    pub below: f32,
}
pub trait Measure {
    /// What the letters are drawn with: a font, a size and the like.
    type Face: Copy;
    /// Pixels from where `letter` begins to where `next` does, the one after it on the
    /// line.
    fn step(&mut self, letter: char, next: Option<char>, face: Self::Face) -> f32;
    fn height(&mut self, face: Self::Face) -> Height;
}

/// Where lines stand that are shorter than the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Middle,
    Right,
}
/// A box in the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Its bytes of the text, without the break or the spaces that end it.
    pub bytes: Range<usize>,
    pub area: Area,
    /// Where its letters stand.
    pub foot: f32,
    /// Its letters among those of the whole text.
    letters: Range<usize>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Letter<F> {
    /// Where it is in the text.
    pub byte: usize,
    pub letter: char,
    pub face: F,
    pub x: f32,
}
#[derive(Clone, Debug)]
pub struct Layout<F> {
    lines: Vec<Line>,
    letters: Vec<Letter<F>>,
}
impl<F: Copy> Layout<F> {
    /// Break `text` into lines of at most `room` pixels: at `\n`, between words where that
    /// is possible, and within a longer word. `f32::INFINITY` breaks only at `\n`.
    /// `faces` says from which byte on letters look so; the first is for byte 0.
    pub fn new<M: Measure<Face = F>>(
        measure: &mut M,
        text: &str,
        faces: &[(usize, F)],
        room: f32,
        side: Side,
    ) -> Self {
        assert!(faces.first().is_some_and(|(byte, _)| *byte == 0));
        let mut work = Work {
            measure,
            faces,
            room,
            all: Self {
                lines: Vec::new(),
                letters: Vec::new(),
            },
        };
        let mut from = 0;
        for paragraph in text.split('\n') {
            work.paragraph(from, paragraph.strip_suffix('\r').unwrap_or(paragraph));
            from += paragraph.len() + 1;
        }
        let mut all = work.all;
        all.align(room, side);
        all
    }
    fn align(&mut self, room: f32, side: Side) {
        if side == Side::Left {
            return;
        }
        let wide = if room.is_finite() {
            room
        } else {
            self.size().0
        };
        for line in &mut self.lines {
            let free = (wide - line.area.width).max(0.0);
            let left = match side {
                Side::Left => continue,
                Side::Middle => free / 2.0,
                Side::Right => free,
            };
            line.area.x = left;
            for letter in &mut self.letters[line.letters.clone()] {
                letter.x += left;
            }
        }
    }
    /// At least one, also for an empty text.
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }
    /// How far the lines reach to the right and down.
    pub fn size(&self) -> (f32, f32) {
        let right = |l: &Line| l.area.x + l.area.width;
        let last = self.lines[self.lines.len() - 1].area;
        let width = self.lines.iter().map(right).fold(0.0, f32::max);
        (width, last.y + last.height)
    }
    /// Every letter with the line it is on, to draw them.
    pub fn letters(&self) -> impl Iterator<Item = (&Line, &Letter<F>)> {
        let each = |line: &'_ Line| line.letters.clone();
        let lines = self.lines.iter();
        lines.flat_map(move |line| self.letters[each(line)].iter().map(move |l| (line, l)))
    }
    /// The gap between two letters that is nearest to this place, as a byte of the text.
    pub fn at(&self, (x, y): (f32, f32)) -> usize {
        let row = self
            .lines
            .partition_point(|line| line.area.y + line.area.height <= y);
        let line = &self.lines[row.min(self.lines.len() - 1)];
        let letters = &self.letters[line.letters.clone()];
        for (i, letter) in letters.iter().enumerate() {
            if letter.byte >= line.bytes.end {
                break;
            }
            let next = letters
                .get(i + 1)
                .map_or(line.area.x + line.area.width, |l| l.x);
            if x < (letter.x + next) / 2.0 {
                return letter.byte;
            }
        }
        line.bytes.end
    }
    /// Where a caret before this byte stands. Its width is for the program to choose. In a
    /// word that goes on in the next line it stands there.
    pub fn caret(&self, byte: usize) -> Area {
        let after = self.lines.partition_point(|line| line.bytes.start <= byte);
        let line = &self.lines[after.max(1) - 1];
        Area {
            x: self.x(line, byte),
            width: 0.0,
            ..line.area
        }
    }
    /// What is behind the letters of these bytes when they are chosen: a box for each line.
    pub fn boxes(&self, chosen: Range<usize>) -> impl Iterator<Item = Area> + '_ {
        let start = self
            .lines
            .partition_point(|line| line.bytes.end <= chosen.start);
        let end = chosen.end;
        self.lines[start..]
            .iter()
            .take_while(move |line| line.bytes.start < end)
            .filter_map(move |line| {
                let from = chosen.start.max(line.bytes.start);
                let to = chosen.end.min(line.bytes.end);
                let x = (from < to).then(|| self.x(line, from))?;
                Some(Area {
                    x,
                    width: self.x(line, to) - x,
                    ..line.area
                })
            })
    }
    fn x(&self, line: &Line, byte: usize) -> f32 {
        let letters = &self.letters[line.letters.clone()];
        let at = letters.partition_point(|letter| letter.byte < byte);
        let end = line.area.x + line.area.width;
        letters.get(at).map_or(end, |letter| letter.x)
    }
}

struct Work<'a, M: Measure> {
    measure: &'a mut M,
    faces: &'a [(usize, M::Face)],
    room: f32,
    all: Layout<M::Face>,
}
impl<M: Measure> Work<'_, M> {
    fn face(&self, byte: usize) -> M::Face {
        let after = self.faces.partition_point(|(from, _)| *from <= byte);
        self.faces[after - 1].1
    }
    fn paragraph(&mut self, start: usize, text: &str) {
        // The first letter of the line, its first byte, and where the next letter goes.
        let (mut first, mut from, mut x) = (self.all.letters.len(), start, 0.0);
        // Where the line could end: its last byte, how wide it is then, and the letter that
        // the next line begins with.
        let mut cut: Option<(usize, f32, usize)> = None;
        let mut before = '\n';
        let mut letters = text.char_indices().peekable();
        while let Some((at, letter)) = letters.next() {
            let (byte, index) = (start + at, self.all.letters.len());
            let face = self.face(byte);
            let next = letters.peek().map(|(_, next)| *next);
            if letter == ' ' {
                // Spaces at the end of a line hang over its edge.
                if before != ' ' && byte > from {
                    cut = Some((byte, x, index + 1));
                } else if let Some(cut) = &mut cut {
                    cut.2 = index + 1;
                }
            } else if before == '-' && byte > from {
                cut = Some((byte, x, index));
            }
            let mut step = self.step(letter, next, face, x);
            if letter != ' ' && x + step > self.room && index > first {
                let (end, width, begin) = cut.take().unwrap_or((byte, x, index));
                self.line(from..end, first..begin, width);
                let mut moved = self.all.letters.get(begin).map_or(x, |letter| letter.x);
                for i in begin..index {
                    let old = self.all.letters[i];
                    let left = old.x - moved;
                    self.all.letters[i].x = left;
                    if old.letter == '\t' {
                        // Tab stops start at the new margin. Every following
                        // letter moves by the difference in tab widths too.
                        let after = self.all.letters.get(i + 1).map_or(x, |l| l.x);
                        moved = after - (left + self.step('\t', None, old.face, left));
                    }
                }
                (first, from) = (
                    begin,
                    self.all
                        .letters
                        .get(begin)
                        .map_or(byte, |letter| letter.byte),
                );
                x -= moved;
                step = self.step(letter, next, face, x);
                // What went to the next line can be too long for that one as well.
                if x + step > self.room && index > first {
                    self.line(from..byte, first..index, x);
                    (first, from, x) = (index, byte, 0.0);
                    step = self.step(letter, next, face, x);
                }
            }
            self.all.letters.push(Letter {
                byte,
                letter,
                face,
                x,
            });
            x += step;
            before = letter;
        }
        let end = self.all.letters.len();
        self.line(from..start + text.len(), first..end, x);
    }
    fn step(&mut self, letter: char, next: Option<char>, face: M::Face, x: f32) -> f32 {
        if letter != '\t' {
            return self.measure.step(letter, next, face);
        }
        let stop = (self.measure.step(' ', None, face) * TAB).max(1.0);
        ((x / stop) as u32 + 1) as f32 * stop - x
    }
    fn line(&mut self, bytes: Range<usize>, letters: Range<usize>, width: f32) {
        let mut height = self.measure.height(self.face(bytes.start));
        // Other letters that begin within the line.
        let next = self.faces.partition_point(|(from, _)| *from <= bytes.start);
        let inside = |(byte, _): &&(usize, M::Face)| *byte < bytes.end;
        for (_, face) in self.faces[next..].iter().take_while(inside) {
            let other = self.measure.height(*face);
            height.above = height.above.max(other.above);
            height.below = height.below.max(other.below);
        }
        let y = self
            .all
            .lines
            .last()
            .map_or(0.0, |l| l.area.y + l.area.height);
        self.all.lines.push(Line {
            bytes,
            area: Area {
                x: 0.0,
                y,
                width,
                height: height.above + height.below,
            },
            foot: y + height.above,
            letters,
        });
    }
}

/// Letters of one kind and size, from [`Letters::face`] or [`Face::system`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    /// A place in `Letters::files`, or none for the letters of the system.
    file: Option<u16>,
    look: Look,
}
impl Face {
    /// The letters of the windows, which are always there, in the nearest of their sizes.
    /// They know the languages of the system and nothing else.
    pub fn system(size: u16) -> Self {
        let near = |known: &u16| known.abs_diff(size);
        let size = UI_TEXT_SIZES.into_iter().min_by_key(near).unwrap_or(16);
        Self {
            file: None,
            look: Look::plain(f32::from(size)),
        }
    }
    /// The same letters in another size.
    pub fn sized(self, size: f32) -> Self {
        if self.file.is_none() {
            return Self::system(size as u16);
        }
        let size = size.clamp(1.0, 1000.0);
        Self {
            look: Look { size, ..self.look },
            ..self
        }
    }
}
/// Pixels to draw into: straight ARGB, row by row.
pub struct Picture<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
}

enum File {
    Own(&'static [u8]),
    Computer(Entry, ImageBuffer),
}
impl File {
    fn font(&self) -> Option<Font<'_>> {
        Font::parse(match self {
            Self::Own(bytes) => bytes,
            Self::Computer(_, bytes) => bytes.bytes(),
        })
    }
}
struct Drawn {
    ink: Ink,
    cover: Vec<u8>,
}
/// A letter of a file: where that is, whether it is made thicker and slanted, and which.
type Name = (u16, bool, bool, char);
/// Letters that were drawn, thrown away together when there are too many of them.
const MOST_DRAWN: usize = 4096;
/// The fonts that a program uses, and their letters as far as they were needed.
#[derive(Default)]
pub struct Letters {
    list: Catalogue,
    files: Vec<File>,
    /// The glyph of a letter, and its width for a size of one pixel.
    known: BTreeMap<Name, (u16, f32)>,
    /// How much nearer two letters stand, for a size of one pixel.
    pairs: BTreeMap<(u16, char, char), f32>,
    /// By the size in quarters of a pixel.
    drawn: BTreeMap<(Name, u16), Drawn>,
    cells: Vec<f32>,
}
impl Letters {
    /// Look whether an administrator has changed the fonts. True when a list of them or a
    /// text could look different now. Faces from before stay as they are.
    pub fn refresh(&mut self) -> bool {
        self.list.refresh()
    }
    /// The fonts of the computer, for a person to choose from.
    pub fn typefaces(&self) -> impl Iterator<Item = &Entry> {
        self.list.typefaces()
    }
    /// The letters of a font of the computer, made thicker or slanted when it has no such
    /// style. `None` when it is not there: draw with other ones, and keep the name. It
    /// waits for the disk, so ask from a worker.
    pub fn face(&mut self, typeface: &str, size: f32, bold: bool, italic: bool) -> Option<Face> {
        let entry = *self.list.face(typeface, bold, italic)?;
        let same = |file: &File| matches!(file, File::Computer(e, _) if e.id == entry.id);
        let file = match self.files.iter().position(same) {
            Some(file) => file,
            None => self.add(File::Computer(entry, fonts::load(&entry).ok()?))?,
        };
        Some(Self::styled(
            file,
            size,
            bold && !entry.bold(),
            italic && !entry.italic(),
        ))
    }
    /// The letters of a font file that the program brings along.
    pub fn own(&mut self, bytes: &'static [u8], size: f32) -> Option<Face> {
        let same = |file: &File| matches!(file, File::Own(b) if core::ptr::eq(*b, bytes));
        let file = match self.files.iter().position(same) {
            Some(file) => file,
            None => self.add(File::Own(bytes))?,
        };
        Some(Self::styled(file, size, false, false))
    }
    fn add(&mut self, file: File) -> Option<usize> {
        file.font()?;
        self.files.push(file);
        Some(self.files.len() - 1)
    }
    fn styled(file: usize, size: f32, bold: bool, italic: bool) -> Face {
        let look = Look {
            size: 1.0,
            bold,
            italic,
        };
        let file = u16::try_from(file).ok();
        Face { file, look }.sized(size)
    }
    fn known(&mut self, name: Name) -> (u16, f32) {
        let (file, bold, italic, letter) = name;
        let files = &self.files;
        *self.known.entry(name).or_insert_with(|| {
            let Some(font) = files[usize::from(file)].font() else {
                return (0, 0.0);
            };
            let glyph = font.glyph(letter);
            let look = Look {
                size: 1.0,
                bold,
                italic,
            };
            (glyph, font.step(glyph, &look))
        })
    }
    /// Draw a text with the upper left corner of its lines at `at`. `color` gives the
    /// colour of the letter at a byte of the text, as ARGB.
    pub fn draw(
        &mut self,
        picture: &mut Picture<'_>,
        at: (f32, f32),
        layout: &Layout<Face>,
        mut color: impl FnMut(usize) -> u32,
    ) {
        let bottom = (picture.pixels.len() / picture.width.max(1)) as f32;
        for (line, letter) in layout.letters() {
            let top = at.1 + line.area.y;
            if letter.letter.is_whitespace() || top > bottom || top + line.area.height < 0.0 {
                continue;
            }
            let place = (round(at.0 + letter.x), round(at.1 + line.foot));
            let color = color(letter.byte);
            let face = letter.face;
            let Some(file) = face.file else {
                let size = face.look.size as u16;
                if let Some(g) = ui_text_glyph(letter.letter, size) {
                    let ink = Ink {
                        left: g.left(),
                        top: g.top() as i32 - round(system(size).above),
                        width: g.width() as usize,
                        height: g.height() as usize,
                    };
                    let cover = |x: usize, y: usize| g.alpha(x as u32, y as u32);
                    picture.stamp(place, ink, cover, color);
                }
                continue;
            };
            let name = (file, face.look.bold, face.look.italic, letter.letter);
            if let Some(drawn) = self.drawn(name, face.look) {
                let cover = |x, y| drawn.cover[y * drawn.ink.width + x];
                picture.stamp(place, drawn.ink, cover, color);
            }
        }
    }
    fn drawn(&mut self, name: Name, look: Look) -> Option<&Drawn> {
        let key = (name, round(look.size * 4.0) as u16);
        if !self.drawn.contains_key(&key) {
            let glyph = self.known(name).0;
            let font = self.files[usize::from(name.0)].font()?;
            let ink = font.ink(glyph, &look);
            let mut cover = vec![0; ink.pixels()];
            if self.cells.len() < ink.cells() {
                self.cells.resize(ink.cells(), 0.0);
            }
            font.cover(glyph, &look, ink, &mut self.cells, &mut cover)?;
            if self.drawn.len() == MOST_DRAWN {
                self.drawn.clear();
            }
            self.drawn.insert(key, Drawn { ink, cover });
        }
        self.drawn.get(&key)
    }
}
impl Measure for Letters {
    type Face = Face;
    fn step(&mut self, letter: char, next: Option<char>, face: Face) -> f32 {
        let size = face.look.size;
        let Some(file) = face.file else {
            let glyph = ui_text_glyph(letter, size as u16);
            return glyph.map_or(0.0, |g| g.advance() as f32 / 64.0);
        };
        let (bold, italic) = (face.look.bold, face.look.italic);
        let (glyph, advance) = self.known((file, bold, italic, letter));
        let nearer = next.map_or(0.0, |next| {
            let pair = (file, letter, next);
            if let Some(known) = self.pairs.get(&pair) {
                return *known;
            }
            let after = self.known((file, bold, italic, next)).0;
            let font = self.files[usize::from(file)].font();
            let nearer = font.map_or(0.0, |f| f.kerning(glyph, after) / f.units);
            self.pairs.insert(pair, nearer);
            nearer
        });
        (advance + nearer) * size
    }
    fn height(&mut self, face: Face) -> Height {
        let size = face.look.size;
        if face.file.is_none() {
            return system(size as u16);
        }
        // Room for accents on capitals, whatever the file says about itself.
        Height {
            above: size * 0.95,
            below: size * 0.3,
        }
    }
}
/// The letters of the windows in their line, which is as high as their size says.
fn system(size: u16) -> Height {
    let above = ui_text_glyph('H', size).map_or(0, |g| g.top() + g.height()) as f32;
    let below = (f32::from(size) - above).max(0.0);
    Height { above, below }
}

fn round(value: f32) -> i32 {
    let value = value + 0.5;
    let whole = value as i32;
    whole - i32::from(whole as f32 > value)
}
impl Picture<'_> {
    /// Lay the covered part of a letter over what is there.
    fn stamp(
        &mut self,
        (x, foot): (i32, i32),
        ink: Ink,
        cover: impl Fn(usize, usize) -> u8,
        color: u32,
    ) {
        for row in 0..ink.height {
            let y = i64::from(foot) + i64::from(ink.top) + row as i64;
            let Some(line) = usize::try_from(y).ok().and_then(|y| {
                let from = y.checked_mul(self.width)?;
                self.pixels.get_mut(from..from.checked_add(self.width)?)
            }) else {
                continue;
            };
            for column in 0..ink.width {
                let x = i64::from(x) + i64::from(ink.left) + column as i64;
                let pixel = usize::try_from(x).ok().and_then(|x| line.get_mut(x));
                if let (Some(pixel), 1..) = (pixel, cover(column, row)) {
                    *pixel = over(*pixel, color, cover(column, row).into());
                }
            }
        }
    }
}
/// `color`, of which `cover` parts in 255 are there, over another one.
fn over(under: u32, color: u32, cover: u32) -> u32 {
    let above = (color >> 24) * cover;
    let below = (under >> 24) * (255 * 255 - above) / 255;
    let all = above + below;
    if all == 0 {
        return 0;
    }
    let part = |shift: u32| {
        let (a, b) = (color >> shift & 255, under >> shift & 255);
        ((a * above + b * below + all / 2) / all) << shift
    };
    (all + 127) / 255 << 24 | part(16) | part(8) | part(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::{String, ToString};

    /// Every letter is as wide as its face says, and two thirds of that are above.
    struct Even;
    impl Measure for Even {
        type Face = u8;
        fn step(&mut self, _: char, _: Option<char>, face: u8) -> f32 {
            f32::from(face)
        }
        fn height(&mut self, face: u8) -> Height {
            Height {
                above: f32::from(face),
                below: f32::from(face) / 2.0,
            }
        }
    }
    fn lay(text: &str, letters: usize) -> Layout<u8> {
        Layout::new(
            &mut Even,
            text,
            &[(0, 10)],
            letters as f32 * 10.0,
            Side::Left,
        )
    }
    fn lines(text: &str, letters: usize) -> Vec<String> {
        let layout = lay(text, letters);
        // Nothing sticks out, and each letter is where the ones before it end.
        for (line, letter) in layout.letters() {
            let nth = text[line.bytes.start..letter.byte].chars().count();
            assert_eq!(letter.x, nth as f32 * 10.0, "{text:?}");
        }
        for line in &layout.lines {
            let shown = text[line.bytes.clone()].trim_end();
            assert!(shown.chars().count() <= letters.max(1), "{shown:?}");
        }
        let texts = layout
            .lines
            .iter()
            .map(|l| text[l.bytes.clone()].to_string());
        texts.collect()
    }

    #[test]
    fn lines_end_between_words() {
        assert_eq!(lines("jeden dwa trzy", 9), ["jeden dwa", "trzy"]);
        assert_eq!(lines("jeden dwa trzy", 8), ["jeden", "dwa trzy"]);
        assert_eq!(lines("jeden   dwa", 6), ["jeden", "dwa"]);
        assert_eq!(lines("zażółć gęślą", 7), ["zażółć", "gęślą"]);
        assert_eq!(lines("czarno-biały", 8), ["czarno-", "biały"]);
        // A word that is too long, after one that is not.
        assert_eq!(lines("a bcdefgh ij", 3), ["a", "bcd", "efg", "h", "ij"]);
        assert_eq!(lines("abc", 0), ["a", "b", "c"]);
        // Breaks of the text itself.
        assert_eq!(lines("", 5), [""]);
        assert_eq!(lines("a\r\n\nb\n", 5), ["a", "", "b", ""]);
        assert_eq!(lines("  a", 2), ["  ", "a"]);
        assert_eq!(lines("ab   ", 2), ["ab   "]);
    }
    #[test]
    fn the_same_place_is_found_again() {
        let text = "jeden dwa\ntrzydzieści cztery\n";
        let layout = lay(text, 7);
        for (byte, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let caret = layout.caret(byte);
            let found = layout.at((caret.x + 1.0, caret.y + 1.0));
            // Only a space that ends a line has no place of its own.
            assert!(
                found == byte || text[byte..].starts_with(' '),
                "{byte} {found}"
            );
        }
        assert_eq!(layout.at((-5.0, -5.0)), 0);
        assert_eq!(layout.at((999.0, 1.0)), "jeden".len());
        assert_eq!(layout.at((999.0, 999.0)), text.len());
        // In a word that goes on in the next line the caret stands there.
        let cut = layout.lines[2].bytes.end;
        assert_eq!(&text[..cut], "jeden dwa\ntrzydzi");
        assert_eq!((layout.caret(cut).x, layout.caret(cut).y), (0.0, 45.0));
    }
    #[test]
    fn chosen_letters_have_a_box_on_each_line() {
        let layout = lay("jeden dwa\n\ntrzy", 6);
        let boxes: Vec<_> = layout.boxes(3..13).map(|b| (b.x, b.y, b.width)).collect();
        assert_eq!(
            boxes,
            [(30.0, 0.0, 20.0), (0.0, 15.0, 30.0), (0.0, 45.0, 20.0)]
        );
        assert_eq!(layout.boxes(4..4).count(), 0);
    }
    #[test]
    fn letters_of_different_sizes_stand_on_one_foot() {
        let faces = [(0, 10), (2, 20), (3, 10)];
        let layout = Layout::new(&mut Even, "abCd\ne", &faces, 60.0, Side::Right);
        let line = &layout.lines[0];
        assert_eq!(
            (line.foot, line.area.height, line.area.width),
            (20.0, 30.0, 50.0)
        );
        let x: Vec<_> = layout.letters().map(|(_, l)| l.x).collect();
        assert_eq!(x, [10.0, 20.0, 30.0, 50.0, 50.0]);
        assert_eq!(layout.lines[1].foot, 40.0);
        // Without an edge the widest line is the room.
        let layout = Layout::new(
            &mut Even,
            "abcd\nef",
            &[(0, 10)],
            f32::INFINITY,
            Side::Middle,
        );
        assert_eq!(
            (layout.lines[1].area.x, layout.size()),
            (10.0, (40.0, 30.0))
        );
    }
    #[test]
    fn a_tab_goes_to_the_next_stop() {
        let layout = lay("a\tb\t\tc", 100);
        let x: Vec<_> = layout.letters().map(|(_, l)| l.x).collect();
        assert_eq!(x, [0.0, 10.0, 40.0, 50.0, 80.0, 120.0]);
    }

    #[test]
    fn wrapped_tabs_and_trailing_spaces_use_the_visible_line() {
        let layout = lay("a b\tc", 4);
        assert_eq!(layout.lines().len(), 3);
        assert_eq!(layout.lines()[1].area.width, 40.0);
        assert_eq!(layout.caret(4).x, 0.0);
        let layout = lay("a    b", 4);
        assert_eq!(layout.at((32.0, 0.0)), 1);
        assert_eq!(layout.at((0.0, 15.0)), 5);
        assert_eq!(layout.boxes(5..6).count(), 1);
        assert_eq!(layout.boxes(1..5).count(), 0);
    }

    fn ink(letters: &mut Letters, face: Face, text: &str) -> (Vec<u32>, f32) {
        let layout = Layout::new(letters, text, &[(0, face)], f32::INFINITY, Side::Left);
        let mut pixels = vec![0xffff_ffff; 300 * 60];
        let mut picture = Picture {
            pixels: &mut pixels,
            width: 300,
        };
        letters.draw(&mut picture, (10.0, 5.0), &layout, |_| 0xff00_0000);
        (pixels, layout.size().0)
    }
    /// The columns and the rows that have something in them.
    fn reach(pixels: &[u32]) -> (Range<usize>, Range<usize>) {
        let dark = |p: &u32| *p & 255 < 128;
        let all = pixels.iter().enumerate().filter(|(_, p)| dark(p));
        let (mut x, mut y) = (usize::MAX..0, usize::MAX..0);
        for (i, _) in all {
            x = x.start.min(i % 300)..x.end.max(i % 300 + 1);
            y = y.start.min(i / 300)..y.end.max(i / 300 + 1);
        }
        (x, y)
    }
    #[test]
    fn letters_of_the_system_and_of_a_font_are_drawn_where_they_were_measured() {
        let computer = osaiku_testkit::Computer::new();
        let file = osaiku_testkit::font("Ula", "Regular", 400);
        computer.add_font("Ula", "Regular", &file);
        let _running = computer.run();
        let mut letters = Letters::default();
        assert!(letters.face("Ula", 24.0, false, false).is_none());
        assert!(letters.refresh() && letters.typefaces().count() == 1);
        let ula = letters.face("ula", 24.0, false, false).unwrap();
        for face in [Face::system(16), ula] {
            let (pixels, width) = ink(&mut letters, face, "HHHH");
            let foot = 5.0 + letters.height(face).above;
            let (x, y) = reach(&pixels);
            assert!(
                x.start >= 10 && x.end as f32 <= 11.0 + width,
                "{x:?} {width}"
            );
            assert!(x.len() as f32 > width * 0.7, "{x:?} {width}");
            assert!((y.end as f32 - foot).abs() <= 1.0, "{y:?} {foot}");
        }
        // The file has no bold letters: they are made of the ones it has.
        let bold = letters.face("Ula", 24.0, true, false).unwrap();
        let dark = |pixels: &[u32]| pixels.iter().filter(|p| **p & 255 < 128).count();
        let (thin, _) = ink(&mut letters, ula, "HHHH");
        let (thick, _) = ink(&mut letters, bold, "HHHH");
        assert!(dark(&thick) > dark(&thin));
        assert_eq!(letters.files.len(), 1);
        // One that was read stays when an administrator removes it.
        computer.remove_font("Ula", "Regular");
        assert!(letters.refresh() && letters.face("Ula", 9.0, false, false).is_none());
        assert_eq!(ink(&mut letters, ula, "HHHH").0, thin);
    }
    #[test]
    fn text_goes_over_what_is_there() {
        assert_eq!(over(0xffff_ffff, 0xff00_0000, 255), 0xff00_0000);
        assert_eq!(over(0xff12_3456, 0xff00_0000, 0), 0xff12_3456);
        assert_eq!(over(0, 0xff12_3456, 255), 0xff12_3456);
        // Nothing is mixed with the colour of a clear pixel.
        assert_eq!(over(0x00ff_ffff, 0xff12_3456, 51), 0x3312_3456);
        assert_eq!(over(0xffff_ffff, 0x8000_0000, 255) >> 24, 255);
        assert_eq!([round(-0.6), round(-0.4), round(1.5)], [-1, 0, 2]);
    }
}
