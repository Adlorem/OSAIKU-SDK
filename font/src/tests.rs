use super::*;
use osaiku_testkit::font as sample;
use std::{string::String, vec, vec::Vec};

#[test]
fn a_font_tells_its_names_and_measures() {
    let file = sample("Blok Ładny", "Bold Italic", 700);
    let font = Font::parse(&file).unwrap();
    assert_eq!(font.family().as_str(), "Blok Ładny");
    assert_eq!(font.style().as_str(), "Bold Italic");
    assert_eq!(
        (font.units, font.ascent, font.descent),
        (1000.0, 800.0, 200.0)
    );
    assert_eq!((font.weight, font.italic, font.glyphs), (700, false, 114));
    assert_eq!(font.advance(font.glyph(' ')), 250.0);
    assert_eq!(font.advance(font.glyph('!')), 630.0);
    assert_eq!(font.advance(font.glyph('ż')), 500.0);
    assert_eq!(font.glyph('\u{2028}'), 0);
    assert_eq!(font.kerning(1, 2), 0.0);
    assert!(Font::parse(&[]).is_none() && Font::parse(b"OTTO").is_none());
    let regular = sample("Blok", "Regular", 400);
    assert_eq!(Font::parse(&regular).unwrap().weight, 400);
}

fn picture(font: &Font, c: char, look: &Look) -> (Ink, Vec<u8>) {
    let glyph = font.glyph(c);
    let ink = font.ink(glyph, look);
    // What was there before must not matter.
    let mut cells = vec![f32::NAN; ink.cells()];
    let mut out = vec![9; ink.pixels()];
    font.cover(glyph, look, ink, &mut cells, &mut out).unwrap();
    (ink, out)
}
fn area(picture: &(Ink, Vec<u8>)) -> f32 {
    picture.1.iter().map(|v| f32::from(*v) / 255.0).sum()
}

#[test]
fn a_letter_covers_its_part_of_every_pixel() {
    let file = sample("Blok", "Regular", 400);
    let font = Font::parse(&file).unwrap();
    // From 0.5 to 4.5 pixels across (the letter is 500 wide with 50 on each side)
    // and 8 high.
    let letter = ('!'..='~').find(|c| font.advance(font.glyph(*c)) == 500.0);
    let plain = Look::plain(10.0);
    let (ink, out) = picture(&font, letter.unwrap(), &plain);
    let want = Ink {
        left: 0,
        top: -8,
        width: 5,
        height: 8,
    };
    assert_eq!(ink, want);
    for row in out.chunks_exact(5) {
        assert_eq!(row, [128, 255, 255, 255, 128]);
    }
    assert_eq!(font.step(font.glyph(letter.unwrap()), &plain), 5.0);
    // A slanted letter has the same area, a bold one is larger and wider.
    let look = |bold, italic| Look {
        size: 40.0,
        bold,
        italic,
    };
    let normal = area(&picture(&font, 'a', &look(false, false)));
    let slanted = picture(&font, 'a', &look(false, true));
    assert!((area(&slanted) - normal).abs() < normal * 0.01);
    assert!(slanted.0.width > picture(&font, 'a', &look(false, false)).0.width);
    assert!(area(&picture(&font, 'a', &look(true, false))) > normal * 1.02);
    let glyph = font.glyph('a');
    assert!(font.step(glyph, &look(true, false)) > font.step(glyph, &look(false, true)));
}

#[test]
fn nothing_is_drawn_without_room_or_size() {
    let file = sample("Blok", "Regular", 400);
    let font = Font::parse(&file).unwrap();
    assert_eq!(
        font.ink(font.glyph(' '), &Look::plain(20.0)),
        Ink::default()
    );
    for size in [0.0, -1.0, f32::NAN, f32::INFINITY, 3000.0] {
        assert_eq!(font.ink(5, &Look::plain(size)), Ink::default());
    }
    let look = Look::plain(20.0);
    let ink = font.ink(5, &look);
    let (mut cells, mut out) = (vec![0.0; ink.cells()], vec![0; ink.pixels()]);
    assert!(font
        .cover(5, &look, ink, &mut cells[1..], &mut out)
        .is_none());
    assert!(font
        .cover(5, &look, ink, &mut cells, &mut out[1..])
        .is_none());
    assert!(font.cover(5, &look, ink, &mut cells, &mut out).is_some());
    // A picture placed elsewhere loses what does not fit and nothing else happens.
    let small = Ink {
        left: 3,
        top: -4,
        width: 2,
        height: 9,
    };
    font.cover(5, &look, small, &mut cells, &mut out).unwrap();
}

fn use_font(data: &[u8]) {
    let Some(font) = Font::parse(data) else {
        return;
    };
    let _ = (font.family(), font.style());
    let look = Look {
        size: 12.0,
        bold: true,
        italic: true,
    };
    for c in "Aż&\u{e9}\u{1f600}".chars() {
        let glyph = font.glyph(c);
        let _ = (font.step(glyph, &look), font.kerning(glyph, 3));
        let ink = font.ink(glyph, &look);
        if ink.cells() < 1 << 16 {
            let (mut cells, mut out) = (vec![0.0; ink.cells()], vec![0; ink.pixels()]);
            font.cover(glyph, &look, ink, &mut cells, &mut out).unwrap();
        }
    }
}

#[test]
fn damaged_fonts_never_stop_the_program() {
    let good = sample("Blok", "Regular", 400);
    for end in 0..good.len() {
        use_font(&good[..end]);
    }
    let mut data = good.clone();
    for i in 0..good.len() {
        for value in [0, 1, 127, 255] {
            data[i] = value;
            use_font(&data);
        }
        data[i] = good[i];
    }
}

type Piece = (char, Vec<(f32, f32)>);

/// Records an outline, one letter per piece.
#[derive(Default)]
struct Log(Vec<Piece>);

impl Outline for Log {
    fn move_to(&mut self, to: (f32, f32)) {
        self.0.push(('m', vec![to]));
    }
    fn line_to(&mut self, to: (f32, f32)) {
        self.0.push(('l', vec![to]));
    }
    fn quad_to(&mut self, control: (f32, f32), to: (f32, f32)) {
        self.0.push(('q', vec![control, to]));
    }
    fn cubic_to(&mut self, first: (f32, f32), second: (f32, f32), to: (f32, f32)) {
        self.0.push(('c', vec![first, second, to]));
    }
    fn close(&mut self) {
        self.0.push(('z', vec![]));
    }
}

/// A list of byte strings as the Compact Font Format stores them.
fn list(items: &[&[u8]]) -> Vec<u8> {
    let mut out = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    out.push(2);
    let mut at = 1u16;
    out.extend(at.to_be_bytes());
    for item in items {
        at += item.len() as u16;
        out.extend(at.to_be_bytes());
    }
    out.extend(items.concat());
    out
}

/// A font program with the given glyphs and one global and local routine.
fn compact(glyphs: &[&[u8]], global: &[u8], local: &[u8]) -> Vec<u8> {
    let start = [&[1, 0, 4, 2][..], &list(&[b"T"])].concat();
    let middle = [list(&[]), list(&[global])].concat();
    let shapes = list(glyphs);
    // Numbers of five bytes keep the size of the dictionary fixed.
    let number = |v: usize| [&[29][..], &(v as u32).to_be_bytes()].concat();
    let first = start.len() + (7 + 17) + middle.len();
    let private = [number(6), vec![19]].concat();
    let end = number(first + shapes.len());
    let top = [
        number(first),
        vec![17],
        number(private.len()),
        end,
        vec![18],
    ]
    .concat();
    [
        start,
        list(&[&top]),
        middle,
        shapes,
        private,
        list(&[local]),
    ]
    .concat()
}

fn trace(code: &[u8]) -> Vec<Piece> {
    // The global routine draws 9 to the right, the local one 9 up.
    let data = compact(&[code, code], &[148, 6, 11], &[148, 7, 11]);
    let mut log = Log::default();
    let font = cff::Cff::new(Data(&data)).unwrap();
    font.outline(1, &mut log);
    log.0
}

/// A number from -107 to 107 as one byte.
fn n(v: i32) -> u8 {
    (139 + v) as u8
}

fn kinds(log: &[Piece]) -> String {
    log.iter().map(|piece| piece.0).collect()
}

#[test]
fn postscript_outlines_follow_the_operators() {
    // Width, hints and a mask before the first move, both routines, end.
    let hints = [n(50), n(1), n(2), 18, n(1), n(2), 19, 0xc0];
    let lines = [
        n(10),
        n(20),
        21,
        n(-107),
        29,
        n(-107),
        10,
        n(-4),
        n(-5),
        5,
        14,
    ];
    let log = trace(&[&hints[..], &lines].concat());
    assert_eq!(kinds(&log), "mlllz");
    assert_eq!(log[0].1, [(10.0, 20.0)]);
    assert_eq!(log[1].1, [(19.0, 20.0)]);
    assert_eq!(log[2].1, [(19.0, 29.0)]);
    assert_eq!(log[3].1, [(15.0, 24.0)]);
    // Curves that begin level, then upright with a last step off the axis.
    let steps = [1, 2, 3, 4, 5, 6, 7, 8, 9].map(n);
    let log = trace(&[&[n(0), 22][..], &steps, &[31, 14]].concat());
    assert_eq!(log[1].1, [(1.0, 0.0), (3.0, 3.0), (3.0, 7.0)]);
    assert_eq!(log[2].1, [(3.0, 12.0), (9.0, 19.0), (17.0, 28.0)]);
    let level = [n(9), n(1), n(2), n(3), n(4), 27];
    let upright = [n(1), n(2), n(3), n(4), 26, 14];
    let log = trace(&[&[n(0), 4][..], &level, &upright].concat());
    assert_eq!(log[1].1, [(1.0, 9.0), (3.0, 12.0), (7.0, 12.0)]);
    assert_eq!(log[2].1, [(7.0, 13.0), (9.0, 16.0), (9.0, 20.0)]);
    // A level flex returns to its height.
    let log = trace(&[&[n(0), 22][..], &steps[..7], &[12, 34, 14]].concat());
    assert_eq!(log[1].1, [(1.0, 0.0), (3.0, 3.0), (7.0, 3.0)]);
    assert_eq!(log[2].1, [(12.0, 3.0), (18.0, 0.0), (25.0, 0.0)]);
    let log = trace(&[&[n(0), 22][..], &[n(1); 10], &[n(3), 12, 37, 14]].concat());
    assert_eq!(log[2].1[2], (0.0, 8.0));
    // A line before the first move and an unknown operator draw nothing.
    assert!(trace(&[n(1), n(1), 5]).is_empty());
    assert_eq!(kinds(&trace(&[n(1), n(1), 21, n(5), 6, 0])), "mlz");
}

#[test]
fn damaged_postscript_fonts_finish() {
    // A routine that calls itself, and a stack without end.
    let data = compact(&[&[n(-107), 10]], &[14], &[n(-107), 10]);
    let font = cff::Cff::new(Data(&data)).unwrap();
    font.outline(0, &mut Log::default());
    assert!(trace(&[n(0); 200]).is_empty());
    let code = [n(0), n(0), 21, n(9), n(9), 5, n(-107), 10, n(-107), 29, 14];
    let good = compact(&[&code], &[148, 6, 11], &[148, 7, 11]);
    for i in 0..good.len() {
        for value in [0, 1, 127, 255, 30, 29] {
            let mut data = good.clone();
            data[i] = value;
            for data in [&data[..], &good[..i]] {
                if let Some(font) = cff::Cff::new(Data(data)) {
                    font.outline(0, &mut Log::default());
                }
            }
        }
    }
}

#[test]
fn bold_moves_every_side_outwards() {
    // A square with a square hole, drawn the TrueType way.
    let square = |out: &mut dyn Outline, points: [(f32, f32); 4]| {
        out.move_to(points[0]);
        points[1..].iter().for_each(|p| out.line_to(*p));
        out.close();
    };
    let outer = [(0.0, 0.0), (0.0, 100.0), (100.0, 100.0), (100.0, 0.0)];
    let inner = [(30.0, 30.0), (70.0, 30.0), (70.0, 70.0), (30.0, 70.0)];
    let mut area = bold::Area::default();
    square(&mut area, outer);
    square(&mut area, inner);
    assert_eq!(area.sum, -2.0 * (10000.0 - 1600.0));
    let mut log = Log::default();
    let mut bold = bold::Bold::new(&mut log, 5.0, area.sum);
    square(&mut bold, outer);
    square(&mut bold, inner);
    let near = |p: &(f32, f32), edges: [f32; 2]| {
        let on = |v: f32| edges.iter().any(|e| (v - e).abs() < 1.0e-3);
        on(p.0) && on(p.1)
    };
    let points: Vec<_> = log.0.iter().flat_map(|l| l.1.clone()).collect();
    assert_eq!(points.len(), 10);
    assert!(points[..5].iter().all(|p| near(p, [-5.0, 105.0])));
    assert!(points[5..].iter().all(|p| near(p, [35.0, 65.0])));
}
