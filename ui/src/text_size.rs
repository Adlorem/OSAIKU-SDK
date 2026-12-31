//! How large text is. Styles and programs name what a text is for, and the
//! sizes stand here once: `font-size: text(body)` in CSS, [`BODY`] in Rust.
//!
//! A person who sees poorly may have all of them larger. One [`Level`] holds
//! for the whole process, like its language: the system selects it before it asks
//! for a frame, and every view that is bound afterwards follows. What stands
//! around the text grows by the same step, so a larger text still has its room.
//!
//! A size in pixels, `font-size: 18px`, never changes. `text-size-adjust: none`
//! keeps an element and everything in it as it was drawn, on the root element
//! the whole window: for a layout that has no room for larger text. With
//! `text-size-adjust: text` the texts grow and every length stays: for a layout
//! whose places the host gives in pixels.
use crate::{virtual_list, Decoration, Document, Kind, Node, Style, FIT_WIDTH};
use core::sync::atomic::{AtomicU8, Ordering};

/// The size of a text by its purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size(u16);
/// Marks, and views without room for more.
pub const TINY: Size = Size(12);
/// Captions, table headings, secondary facts.
pub const NOTE: Size = Size(14);
/// Lists, buttons, fields, paths: nearly everything.
pub const BODY: Size = Size(16);
/// Titles of windows, cards and dialogs.
pub const HEADING: Size = Size(18);
/// The first heading of a page.
pub const LARGE: Size = Size(20);
/// A measured value that is the point of a view.
pub const FIGURE: Size = Size(24);
/// A single sign in place of a picture, and a code to copy by hand.
pub const SIGN: Size = Size(32);
const NAMES: [(&str, Size); 7] = [
    ("tiny", TINY),
    ("note", NOTE),
    ("body", BODY),
    ("heading", HEADING),
    ("large", LARGE),
    ("figure", FIGURE),
    ("sign", SIGN),
];
impl Size {
    /// Pixels at the standard level, for tables and tests.
    pub const fn standard(self) -> u16 {
        self.0
    }
    /// Pixels now, for a text that the program measures itself.
    pub fn px(self) -> u16 {
        at(level(), self.0)
    }
}
/// The size that CSS calls `text(name)`.
pub fn named(name: &str) -> Option<Size> {
    NAMES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, size)| *size)
}

/// How much larger than usual text is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Level {
    #[default]
    Standard,
    Larger,
    Large,
    Largest,
}
pub const LEVELS: [Level; 4] = [Level::Standard, Level::Larger, Level::Large, Level::Largest];
impl Level {
    /// The index a host stores and transports.
    pub const fn index(self) -> u32 {
        self as u32
    }
    pub const fn from_index(index: u32) -> Option<Self> {
        if index < LEVELS.len() as u32 {
            Some(LEVELS[index as usize])
        } else {
            None
        }
    }
    /// This level, or the largest one before it with which a desktop of this
    /// size still holds the start menu, the sign-in page and every question of
    /// the system. A desktop without room for any other keeps the standard one.
    pub const fn fitting(self, width: u32, height: u32) -> Self {
        let mut index = self as usize;
        while index > 0 {
            let level = LEVELS[index];
            if level.natural(width) >= LEAST.0 && level.natural(height) >= LEAST.1 {
                break;
            }
            index -= 1;
        }
        LEVELS[index]
    }
    /// [`length`] at this level, whatever the level of the process is.
    pub const fn length(self, pixels: u32) -> u32 {
        scaled(self, pixels)
    }
    /// [`natural`] at this level.
    pub const fn natural(self, pixels: u32) -> u32 {
        (100 * (pixels + 1) - 1) / PERCENT[self as usize]
    }
    /// [`covering`] at this level.
    pub const fn covering(self, pixels: u32) -> u32 {
        (100 * pixels).div_ceil(PERCENT[self as usize])
    }
}
/// The least desktop, in the lengths of the standard level, for larger text. A
/// quarter larger on 1280 by 720 pixels is still possible.
const LEAST: (u32, u32) = (950, 530);
static LEVEL: AtomicU8 = AtomicU8::new(0);
/// Views bound from now on have text of this level.
pub fn select(level: Level) {
    LEVEL.store(level as u8, Ordering::Relaxed);
}
pub fn level() -> Level {
    LEVELS[usize::from(LEVEL.load(Ordering::Relaxed)) % LEVELS.len()]
}

/// The glyph tables, and what each size becomes at each level. No table is
/// larger than the last one, so the largest sizes stop there.
const SIZES: [[u16; 4]; 9] = [
    [12, 14, 16, 18],
    [14, 16, 18, 22],
    [16, 18, 20, 24],
    [18, 20, 22, 28],
    [20, 22, 24, 32],
    [22, 24, 28, 32],
    [24, 28, 32, 32],
    [28, 32, 32, 32],
    [32, 32, 32, 32],
];
/// Lengths grow at least as much as any text does.
const PERCENT: [u32; 4] = [100, 117, 134, 160];
fn at(level: Level, size: u16) -> u16 {
    SIZES
        .iter()
        .find(|row| row[0] == size)
        .map_or(size, |row| row[level as usize])
}
/// A size that a person has chosen for one text, such as an editor's zoom, in
/// pixels now: the choice is made on top of the level.
pub fn chosen(pixels: u16) -> u16 {
    at(level(), pixels)
}
/// A length beside text, in pixels now: for what a program places or measures
/// itself next to a view, such as the height of a row.
pub fn length(pixels: u32) -> u32 {
    scaled(level(), pixels)
}
const fn scaled(level: Level, pixels: u32) -> u32 {
    // Rounded down, so that parts never need more than the whole they fill.
    pixels * PERCENT[level as usize] / 100
}

/// The other way round: how much a length in pixels now is at the standard
/// level, for a layout that is worked out there and grows as a whole. It is the
/// longest one that [`length`] makes no longer than `pixels`, so it gives every
/// length back that `length` has made.
pub fn natural(pixels: u32) -> u32 {
    level().natural(pixels)
}
/// The shortest length at the standard level that [`length`] makes no shorter
/// than `pixels`: the place of a text in such a layout, which must hold all of it.
pub fn covering(pixels: u32) -> u32 {
    level().covering(pixels)
}

/// The text of a resolved style now. A template that a host paints without
/// binding it, such as the frame of a window, still has its marks.
pub(crate) fn text(style: &mut Style) {
    if style.follow & TEXT != 0 {
        style.font_size = at(level(), style.font_size);
    }
}

/// Marks in `Style::follow`, gone once a view is bound: the element's lengths
/// follow the level, and its text does.
pub(crate) const LENGTHS: u8 = 1;
pub(crate) const TEXT: u8 = 2;
/// Only in the wide style: the lengths of the view's root follow the level, and
/// with them the width at which every element of the view changes to its narrow
/// style, also one that keeps its own lengths.
pub(crate) const WINDOW: u8 = 4;

/// Give a freshly copied view the sizes of the level.
pub(crate) fn apply(view: &mut Document) {
    let level = level();
    for i in 0..usize::from(view.list_len) {
        view.lists[i] = list(level, view, i);
    }
    for i in 0..usize::from(view.len) {
        view.nodes[i] = node(level, view.nodes[i]);
    }
    for s in &mut view.state_styles[..usize::from(view.state_style_len)] {
        *s = style(level, *s);
    }
    for d in &mut view.decorations[..usize::from(view.decoration_len)] {
        *d = decoration(level, *d);
    }
}
/// Whether the shared looks of `view` are what the selected level makes of its
/// `template`, for a host that checks a view node by node with [`sized`].
pub fn same_looks(template: &Document, view: &Document) -> bool {
    let level = level();
    let states = usize::from(template.state_style_len);
    let decorations = usize::from(template.decoration_len);
    template.state_style_len == view.state_style_len
        && template.decoration_len == view.decoration_len
        && (0..states).all(|i| style(level, template.state_styles[i]) == view.state_styles[i])
        && (0..decorations)
            .all(|i| decoration(level, template.decorations[i]) == view.decorations[i])
}
pub(crate) fn same_lists(template: &Document, view: &Document) -> bool {
    let level = level();
    template.list_len == view.list_len
        && (0..usize::from(template.list_len)).all(|i| list(level, template, i) == view.lists[i])
}
/// One element of a template as it is in a view bound at the selected level.
pub fn sized(element: Node) -> Node {
    node(level(), element)
}

fn node(level: Level, mut node: Node) -> Node {
    // The height of a list's rows belongs to both widths of the window too, and
    // follows the wide style.
    if node.breakpoint != 0 && node.style.follow & WINDOW != 0 {
        // The narrowest window beyond it, as a program would ask for that.
        let beyond = scaled(level, u32::from(node.breakpoint) + 1);
        node.breakpoint = (beyond - 1).min(4096) as u16;
    }
    node.style = style(level, node.style);
    node.narrow = style(level, node.narrow);
    node
}
fn list(level: Level, view: &Document, index: usize) -> virtual_list::Config {
    let mut list = view.lists[index];
    let follows = view.nodes[..usize::from(view.len)].iter().any(|n| {
        n.kind == Kind::VirtualList
            && usize::from(n.value) == index
            && n.style.follow & LENGTHS != 0
    });
    if follows {
        list.item_height = scaled(level, list.item_height.into()).min(4096) as u16;
    }
    list
}
fn style(level: Level, mut style: Style) -> Style {
    let follow = core::mem::take(&mut style.follow);
    if follow & TEXT != 0 {
        style.font_size = at(level, style.font_size);
    }
    if follow & LENGTHS != 0 {
        let longer = |pixels: u16, most: u16| scaled(level, pixels.into()).min(most.into()) as u16;
        if (0..FIT_WIDTH).contains(&style.width) {
            style.width = longer(style.width as u16, 4096) as i16;
        }
        if style.height != u16::MAX {
            style.height = longer(style.height, 4096);
        }
        style.padding = longer(style.padding, 256);
        style.gap = longer(style.gap, 256);
    }
    style
}
fn decoration(level: Level, mut decoration: Decoration) -> Decoration {
    if core::mem::take(&mut decoration.follows) {
        decoration.radius = scaled(level, decoration.radius.into()).min(255) as u8;
        // A drawn line stays a line; a wide border is room around the text.
        if decoration.border_width > 2 {
            decoration.border_width = scaled(level, decoration.border_width.into())
                .min(Decoration::MAX_BORDER.into()) as u8;
        }
    }
    decoration
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_size_has_its_glyphs_and_room_at_every_level() {
        for level in LEVELS {
            assert_eq!(Level::from_index(level.index()), Some(level));
            for row in SIZES {
                let size = at(level, row[0]);
                assert!(crate::font::ui_text_size_supported(size));
                // What grows around a text is never behind it.
                assert!(
                    scaled(level, row[0].into()) >= size.into(),
                    "{level:?} {size}"
                );
            }
            for (name, size) in NAMES {
                assert_eq!(named(name), Some(size));
                assert!(crate::font::ui_text_size_supported(at(level, size.0)));
            }
        }
        assert_eq!(Level::from_index(4), None);
        assert_eq!(named("huge"), None);
        assert_eq!(length(37), 37);
        assert_eq!((BODY.px(), BODY.standard()), (16, 16));
    }
    #[test]
    fn a_length_comes_back_and_never_needs_more_than_there_is() {
        for level in LEVELS {
            for pixels in 0..4096 {
                assert_eq!(level.natural(level.length(pixels)), pixels);
                let whole = level.natural(pixels);
                assert!(level.length(whole) <= pixels && level.length(whole + 1) > pixels);
                let over = level.covering(pixels);
                assert!(level.length(over) >= pixels);
                assert!(over == 0 || level.length(over - 1) < pixels);
            }
        }
        assert_eq!((natural(37), covering(37)), (37, 37));
    }
    #[test]
    fn a_small_desktop_has_no_room_for_the_largest_text() {
        use Level::*;
        for (width, height, largest) in [
            (3840, 2160, Largest),
            (1920, 1080, Largest),
            (1600, 900, Largest),
            (1440, 810, Large),
            (1366, 768, Large),
            (1280, 720, Large),
            (1138, 640, Larger),
            (1024, 768, Standard),
            (1024, 576, Standard),
            (640, 480, Standard),
        ] {
            for level in LEVELS {
                let shown = level.fitting(width, height);
                let expected = level.index().min(largest.index());
                assert_eq!(shown.index(), expected, "{width}x{height} {level:?}");
            }
        }
    }
}
