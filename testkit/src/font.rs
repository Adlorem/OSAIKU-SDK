//! A font for tests, so that none has to lie beside them.
use std::{vec, vec::Vec};

/// Units per em of [`font`].
const EM: u16 = 1000;
const ASCENT: i16 = 800;
const DESCENT: i16 = -200;

/// The bytes of a small TrueType font with this name. Every character from `!` to
/// `~` and every Polish letter is a block: its own width, which follows from the
/// character, and as high as the ascent. There is a space, and a flat bar for
/// everything else. `weight` is 400 for a regular font and 700 for a bold one.
pub fn font(family: &str, style: &str, weight: u16) -> Vec<u8> {
    let characters: Vec<char> = (' '..='~').chain("ÓóĄąĆćĘęŁłŃńŚśŹźŻż".chars()).collect();
    let mut characters: Vec<u16> = characters.into_iter().map(|c| c as u16).collect();
    characters.sort_unstable();

    let mut shapes = Vec::new();
    let mut places = vec![0u32];
    let mut widths = Vec::new();
    for c in [None]
        .into_iter()
        .chain(characters.iter().copied().map(Some))
    {
        let (width, height) = match c {
            None => (500, 100),
            Some(0x20) => (250, 0),
            Some(c) => (300 + 10 * (c as i16 % 40), ASCENT),
        };
        words(&mut widths, &[width as u16, 50]);
        if height != 0 {
            block(&mut shapes, 50, width - 50, height);
        }
        places.push(shapes.len() as u32);
    }
    let count = places.len() as u16 - 1;

    let mut head = Vec::new();
    words(&mut head, &[1, 0, 1, 0, 0, 0, 0x5f0f, 0x3cf5, 0, EM]);
    head.extend([0; 16]);
    let bold = u16::from(weight >= 700);
    words(&mut head, &[0, 0, EM, EM, bold, 8, 2, 1, 0]);
    let mut hhea = Vec::new();
    words(&mut hhea, &[1, 0, ASCENT as u16, DESCENT as u16]);
    hhea.extend([0; 26]);
    words(&mut hhea, &[count]);
    let mut maxp = Vec::new();
    words(&mut maxp, &[1, 0, count, 4, 1]);
    maxp.extend([0; 22]);
    let mut os2 = Vec::new();
    words(&mut os2, &[4, 500, weight]);
    os2.extend([0; 90]);

    // One segment of the map per character, and the last one that ends it.
    let segments = characters.len() as u16 + 1;
    let mut map = Vec::new();
    words(&mut map, &[0, 1, 3, 1, 0, 12]);
    words(&mut map, &[4, 16 + 8 * segments, 0, 2 * segments, 0, 0, 0]);
    let ends = characters.iter().copied().chain([0xffff]);
    let ends: Vec<u16> = ends.collect();
    words(&mut map, &ends);
    words(&mut map, &[0]);
    words(&mut map, &ends);
    let glyphs = characters.iter().zip(1u16..);
    let deltas = glyphs.map(|(c, glyph)| glyph.wrapping_sub(*c));
    words(&mut map, &deltas.chain([1]).collect::<Vec<u16>>());
    words(&mut map, &vec![0; usize::from(segments)]);

    let mut names = Vec::new();
    let texts = [(1u16, family), (2, style)].map(|(id, text)| {
        let mut bytes = Vec::new();
        words(&mut bytes, &text.encode_utf16().collect::<Vec<_>>());
        (id, bytes)
    });
    words(&mut names, &[0, 2, 30]);
    let mut at = 0;
    for (id, text) in &texts {
        let length = text.len() as u16;
        words(&mut names, &[3, 1, 0x409, *id, length, at]);
        at += length;
    }
    texts.iter().for_each(|(_, text)| names.extend(text));

    let places = places.iter().flat_map(|p| p.to_be_bytes()).collect();
    let tables: [(&[u8; 4], Vec<u8>); 9] = [
        (b"OS/2", os2),
        (b"cmap", map),
        (b"glyf", shapes),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", widths),
        (b"loca", places),
        (b"maxp", maxp),
        (b"name", names),
    ];
    let mut file = Vec::new();
    words(&mut file, &[1, 0, tables.len() as u16, 128, 3, 16]);
    let mut at = 12 + 16 * tables.len();
    for (tag, table) in &tables {
        file.extend(*tag);
        for number in [0, at, table.len()] {
            file.extend((number as u32).to_be_bytes());
        }
        at += table.len().next_multiple_of(4);
    }
    for (_, table) in &tables {
        file.extend(table);
        file.resize(file.len().next_multiple_of(4), 0);
    }
    file
}

fn words(out: &mut Vec<u8>, words: &[u16]) {
    out.extend(words.iter().flat_map(|w| w.to_be_bytes()));
}

/// A rectangle on the baseline as one glyph, clockwise.
fn block(out: &mut Vec<u8>, left: i16, right: i16, height: i16) {
    let signed = |out: &mut Vec<u8>, values: &[i16]| {
        out.extend(values.iter().flat_map(|v| v.to_be_bytes()));
    };
    // One contour of four points on the outline, without instructions.
    signed(out, &[1, left, 0, right, height, 3, 0]);
    out.extend([1; 4]);
    signed(out, &[left, 0, right - left, 0]);
    signed(out, &[0, height, 0, -height]);
}
