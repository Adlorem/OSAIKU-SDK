#![no_std]
//! A font of the computer for the text of a window: the letters of a
//! `ui-text-area` with `drag-pointer`, see `osaiku_ui::text_area::Letters`.
//!
//! A worker loads them with [`Letters::load`]. The window measures its text with
//! `text_area::Type { size, letters }`, hands them out in
//! `WindowApplication::letters`, and asks `text_area::Frame::source_at` where a
//! press landed.
//!
//! A letter is drawn once at a size and kept. One that the font lacks looks as in
//! the rest of the window.
use core::cell::RefCell;
use osaiku_font::{Font, Look};
use osaiku_runtime::{
    abi::{SYSCALL_ERR_INVALID_TARGET, SYSCALL_ERR_LIMIT_EXCEEDED},
    fonts::{self, Entry},
    image_buffer::ImageBuffer,
};
use osaiku_ui::{
    font::ui_text_glyph,
    text_area::{self, LetterPicture},
};

/// Characters whose glyphs and widths are looked up once: Latin with its accents.
const FIRST: usize = 0x180;
const SIDE: usize = LetterPicture::MAX_SIDE as usize;
/// Places for letters that have been drawn, and how many of them are used.
const PLACES: usize = 1024;
const FULL: usize = PLACES * 3 / 4;
/// Words of a place: the letter with its size, where its coverage is, where its ink
/// begins, and how large that is.
const WORDS: usize = 4;
const COVERAGE: usize = 128 * 1024;

/// Pixels of an em at a text size, which is the height of a line of the system's
/// letters. Another font at that size has letters about as large.
fn em(size: u16) -> f32 {
    f32::from(size) * 2048.0 / 2478.0
}
/// Rows from the top of a line to the foot of its letters, as in the atlas.
fn foot(size: u16) -> i32 {
    libm::roundf(f32::from(size) * 1984.0 / 2478.0) as i32
}

pub struct Letters {
    /// Borrows `file`.
    font: Font<'static>,
    /// Glyph and width in font units of the characters below [`FIRST`].
    first: ImageBuffer,
    drawn: RefCell<Drawn>,
    /// Its memory stays where it is and as it is until this is dropped.
    _file: ImageBuffer,
}
/// The letters drawn so far. When there is no room for another one, all are drawn
/// again as they are needed.
struct Drawn {
    places: ImageBuffer,
    coverage: ImageBuffer,
    cells: ImageBuffer,
    count: usize,
    used: usize,
}

impl Letters {
    /// The letters of a font of the computer. It waits for the disk: call it from a
    /// worker. `SYSCALL_ERR_INVALID_TARGET` says that the file is no font.
    pub fn load(entry: &Entry) -> Result<Self, isize> {
        Self::new(fonts::load(entry)?)
    }
    /// The letters of a font file.
    pub fn new(file: ImageBuffer) -> Result<Self, isize> {
        let bytes: *const [u8] = file.bytes();
        // SAFETY: the bytes lie in pages or on the heap, not in `file` itself, so they
        // stay where they are when it moves. Nobody writes to them any more, and they
        // live as long as the font, which does not leave this structure.
        let font = Font::parse(unsafe { &*bytes }).ok_or(SYSCALL_ERR_INVALID_TARGET)?;
        let room = |len| ImageBuffer::new(len).ok_or(SYSCALL_ERR_LIMIT_EXCEEDED);
        let mut first = room(FIRST * 4)?;
        for (c, record) in (0u8..=255)
            .map(char::from)
            .chain('\u{100}'..)
            .zip(first.words_mut().chunks_exact_mut(2))
        {
            let glyph = font.glyph(c);
            record.copy_from_slice(&[glyph, font.advance(glyph) as u16]);
        }
        Ok(Self {
            font,
            first,
            drawn: RefCell::new(Drawn {
                places: room(PLACES * WORDS * 4)?,
                coverage: room(COVERAGE)?,
                cells: room((SIDE + 1) * SIDE * 4 + SIDE * SIDE)?,
                count: 0,
                used: 0,
            }),
            _file: file,
        })
    }
    /// The glyph of a letter and its width in font units, if the font has it.
    fn glyph(&self, letter: char) -> Option<(u16, f32)> {
        let place = 2 * letter as usize;
        let (glyph, width) = match self.first.words().get(place..place + 2) {
            Some(record) => (record[0], f32::from(record[1])),
            None => {
                let glyph = self.font.glyph(letter);
                (glyph, self.font.advance(glyph))
            }
        };
        (glyph != 0).then_some((glyph, width))
    }
}

impl text_area::Letters for Letters {
    fn advance(&self, letter: char, size: u16) -> u32 {
        match self.glyph(letter) {
            Some((_, width)) => libm::roundf(width / self.font.units * em(size) * 64.0) as u32,
            None => ui_text_glyph(letter, size).map_or(0, |g| g.advance()),
        }
    }
    fn picture(&self, letter: char, size: u16, draw: &mut dyn FnMut(&LetterPicture<'_>)) {
        if let Some((glyph, _)) = self.glyph(letter) {
            // Nobody draws a letter while another one is handed out.
            let Ok(mut drawn) = self.drawn.try_borrow_mut() else {
                return;
            };
            if let Some(picture) = drawn.letter(&self.font, letter, glyph, size) {
                if picture.width != 0 {
                    draw(&picture);
                }
                return;
            }
        }
        // A letter that the font lacks, or that is too large for the card.
        if let Some(g) = ui_text_glyph(letter, size).filter(|g| g.width() != 0) {
            draw(&LetterPicture {
                left: g.left(),
                top: g.top() as i32,
                width: g.width(),
                height: g.height(),
                coverage: g.packed_coverage(),
            });
        }
    }
}

impl Drawn {
    /// The picture of a letter, drawn when it is not here yet. `None` for one that is
    /// larger than a picture may be.
    fn letter(
        &mut self,
        font: &Font<'_>,
        letter: char,
        glyph: u16,
        size: u16,
    ) -> Option<LetterPicture<'_>> {
        // A character has 21 bits, and no size of a window needs more than ten.
        let key = u32::from(size) << 21 | letter as u32;
        if size == 0 || size >= 1 << 10 {
            return None;
        }
        let mut place = self.place(key);
        if self.places.pixels()[place] != key {
            let look = Look::plain(em(size));
            let ink = font.ink(glyph, &look);
            if ink.width.max(ink.height) > SIDE {
                return None;
            }
            let len = LetterPicture::bytes(ink.width as u32, ink.height as u32);
            if self.count == FULL || COVERAGE - self.used < len {
                self.places.pixels_mut().fill(0);
                (self.count, self.used) = (0, 0);
                place = self.place(key);
            }
            let (cells, pixels) = split(self.cells.bytes_mut());
            font.cover(glyph, &look, ink, cells, pixels)?;
            let out = &mut self.coverage.bytes_mut()[self.used..self.used + len];
            for (byte, pair) in out.iter_mut().zip(pixels[..ink.pixels()].chunks(2)) {
                // Sixteen levels, as in the atlas.
                let level = |at: usize| match pair.get(at) {
                    Some(pixel) => ((u32::from(*pixel) * 15 + 127) / 255) as u8,
                    None => 0,
                };
                *byte = level(0) << 4 | level(1);
            }
            let halves = |a: i32, b: i32| (a as u16 as u32) << 16 | u32::from(b as u16);
            self.places.pixels_mut()[place..place + WORDS].copy_from_slice(&[
                key,
                self.used as u32,
                halves(ink.left, foot(size) + ink.top),
                halves(ink.width as i32, ink.height as i32),
            ]);
            self.used += len;
            self.count += 1;
        }
        let word = |at: usize| self.places.pixels()[place + at];
        let half = |word: u32| (i32::from((word >> 16) as i16), i32::from(word as i16));
        let ((left, top), (width, height)) = (half(word(2)), half(word(3)));
        let (width, height) = (width as u32, height as u32);
        let coverage = &self.coverage.bytes()[word(1) as usize..];
        Some(LetterPicture {
            left,
            top,
            width,
            height,
            coverage: &coverage[..LetterPicture::bytes(width, height)],
        })
    }
    /// The first word of the place where a letter is, or where it goes.
    fn place(&self, key: u32) -> usize {
        let places = self.places.pixels();
        let mut at = (key.wrapping_mul(0x9e37_79b1) >> 22) as usize;
        // A quarter of the places is always empty.
        while ![0, key].contains(&places[at * WORDS]) {
            at = (at + 1) % PLACES;
        }
        at * WORDS
    }
}
/// Room to draw one letter: numbers to work with, and its pixels.
fn split(bytes: &mut [u8]) -> (&mut [f32], &mut [u8]) {
    let (cells, pixels) = bytes.split_at_mut((SIDE + 1) * SIDE * 4);
    // SAFETY: all bytes are numbers, and what `align_to_mut` leaves out is empty,
    // because an image buffer is aligned for them.
    let (_, cells, _) = unsafe { cells.align_to_mut::<f32>() };
    (cells, pixels)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use osaiku_ui::text_area::Letters as _;
    use std::vec::Vec;

    fn letters() -> Letters {
        let file = osaiku_testkit::font("Ula", "Regular", 400);
        let mut buffer = ImageBuffer::new(file.len()).unwrap();
        buffer.bytes_mut().copy_from_slice(&file);
        Letters::new(buffer).unwrap()
    }
    type Seen = (i32, i32, u32, u32, Vec<u8>);
    fn seen(letters: &Letters, letter: char, size: u16) -> Option<Seen> {
        let mut seen = None;
        letters.picture(letter, size, &mut |p| {
            assert_eq!(p.coverage.len(), LetterPicture::bytes(p.width, p.height));
            assert!(seen.is_none() && p.width.max(p.height) <= LetterPicture::MAX_SIDE);
            seen = Some((p.left, p.top, p.width, p.height, p.coverage.to_vec()));
        });
        seen
    }

    #[test]
    fn letters_stand_where_those_of_the_window_stand() {
        let own = letters();
        for size in osaiku_ui::text_atlas::UI_TEXT_SIZES {
            // A block between the foot of the letters and the top of the line.
            let (left, top, width, height, coverage) = seen(&own, 'H', size).unwrap();
            let system = ui_text_glyph('H', size).unwrap();
            let system = system.top() + system.height();
            assert!(system.abs_diff(top as u32 + height) <= 1, "{size}");
            assert!((0..=3).contains(&left) && width > 2 && top >= -1);
            assert_eq!(coverage[(width as usize * 3 + 2) / 2] & 15, 15);
            // It ends before the next one begins.
            let room = own.advance('H', size).div_ceil(64) as i32;
            assert!(left + width as i32 <= room);
        }
        assert!(own.advance(' ', 16) > 0 && seen(&own, ' ', 16).is_none());
    }
    #[test]
    fn a_letter_that_the_font_lacks_comes_from_the_window() {
        let own = letters();
        for letter in ['\u{e4}', '\u{151}', '\u{4e00}'] {
            let system = ui_text_glyph(letter, 20).unwrap();
            assert_eq!(own.advance(letter, 20), system.advance());
            let (left, top, width, _, coverage) = seen(&own, letter, 20).unwrap();
            assert_eq!((left, top), (system.left(), system.top() as i32));
            assert_eq!(
                (width, &coverage[..]),
                (system.width(), system.packed_coverage())
            );
        }
        // Too large for the card in one piece, and nothing of the window's own.
        assert!(seen(&own, 'H', 200).is_none());
        assert!(seen(&own, 'H', 0).is_none() && seen(&own, 'H', 2000).is_none());
    }
    #[test]
    fn more_letters_than_there_is_room_for_are_drawn_again() {
        let own = letters();
        for _ in 0..2 {
            for size in 8..=40 {
                for letter in '!'..='~' {
                    let first = seen(&own, letter, size);
                    assert!(first.is_some());
                    assert_eq!(first, seen(&own, letter, size));
                }
            }
        }
        let other = letters();
        for letter in ['A', 'z', '\u{119}'] {
            assert_eq!(seen(&own, letter, 16), seen(&other, letter, 16));
        }
    }
    #[test]
    fn a_file_that_is_no_font_is_refused() {
        let file = ImageBuffer::new(500).unwrap();
        assert_eq!(Letters::new(file).err(), Some(SYSCALL_ERR_INVALID_TARGET));
    }
}
