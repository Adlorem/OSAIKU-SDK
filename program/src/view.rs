//! A view with menus, long lists and lines to write in.
//! `osaiku_runtime::packaged::PackagedView` is enough for a window without them. A menu
//! needs the bound view and its layout, to know where its title is, and a list, to know
//! which rows are seen.
//!
//! The order matters:
//!
//! 1. [`View::bind`] puts the values in;
//! 2. [`View::list`], [`View::scroll`] and [`View::underline`] say what the markup cannot;
//! 3. [`View::arrange`] lays it out;
//! 4. look at [`View::room`] and [`View::rows`] and get ready what they ask for;
//! 5. [`View::write`] or [`View::write_field`] for every line, [`View::shorten`] for a
//!    text that may be too long;
//! 6. [`View::encode`].
use crate::field::Field;
use alloc::boxed::Box;
use core::ops::Range;
use osaiku_ui::{
    language::Domain,
    layout::{Layout, Rect, Workspace},
    menu::{self, Tree},
    state, text_area,
    virtual_list::{realize, requested, Items},
    Bindings, Decoration, Document, Error, MAX_LEAF_TEXT, NO_STATE_STYLE,
};

/// The part of a text that one element can hold, up to the end of a word, and what is left
/// for an element below it.
pub fn part(text: &str) -> (&str, &str) {
    let text = text.trim();
    if text.len() <= MAX_LEAF_TEXT {
        return (text, "");
    }
    let most = text.floor_char_boundary(MAX_LEAF_TEXT);
    let end = text[..most].rfind(char::is_whitespace).unwrap_or(most);
    (text[..end].trim_end(), text[end..].trim_start())
}

/// How long a list is, and how many pixels of it are above its upper edge.
pub struct List {
    pub id: u32,
    pub total: u32,
    pub scroll: u32,
    /// In pixels, where the markup leaves it open.
    pub height: Option<u16>,
}
/// What a list shows in this window.
#[derive(Default)]
pub struct Rows {
    /// The rows that are seen, and a few beside them.
    pub range: Range<u32>,
    /// Never beyond the end of the list, so remember this one.
    pub scroll: u32,
    /// The height of a row and of the list.
    pub row: u32,
    pub height: u32,
}
impl Rows {
    /// How far the list has to be scrolled for a row to be seen: no further than
    /// it takes.
    pub fn reveal(&self, row: u32) -> u32 {
        let top = row * self.row;
        let least = (top + self.row).saturating_sub(self.height).min(top);
        self.scroll.clamp(least, top)
    }
}
/// A line that can be written in: a `ui-text-area`. [`View::write_field`] makes one of a
/// [`Field`].
pub struct Line<'a> {
    pub id: u32,
    /// Of a text with several lines the one with the caret is shown.
    pub text: &'a str,
    pub anchor: usize,
    pub caret: usize,
    /// The first byte that was shown the last time.
    pub left: usize,
    pub shows_caret: bool,
}

pub struct View {
    template: Box<Document>,
    bound: Box<Document>,
    /// With the rows of the lists and the open menus. This one is sent.
    full: Box<Document>,
    layout: Box<Layout>,
    workspace: Box<Workspace>,
}
impl View {
    /// `template` is the `NAME.ui.bin` that the build script made.
    pub fn new(template: &[u8]) -> Self {
        let mut view = Self {
            template: Box::new(Document::EMPTY),
            bound: Box::new(Document::EMPTY),
            full: Box::new(Document::EMPTY),
            layout: Box::new(Layout::EMPTY),
            workspace: Box::new(Workspace::EMPTY),
        };
        Document::decode_into(template, &mut view.template).expect("a view of this SDK");
        view
    }
    /// Put the values into the view.
    pub fn bind(&mut self, data: &impl Bindings, words: Domain) -> Result<(), Error> {
        let words = words.localized(data);
        self.template.bind_into(&words, &mut self.bound)
    }
    /// Every list has to be told: one without a length is empty.
    pub fn list(&mut self, list: List) -> Result<(), Error> {
        let node = self.node(list.id).ok_or(Error::Structure)?;
        let config = usize::from(self.bound.nodes[node].value);
        self.bound.lists[config].total = list.total;
        let node = &mut self.bound.nodes[node];
        node.scroll_y = list.scroll;
        if let Some(height) = list.height {
            (node.style.height, node.narrow.height) = (height, height);
        }
        Ok(())
    }
    /// How far an element with its own scrollbar is scrolled.
    pub fn scroll(&mut self, id: u32, y: u32) -> Result<(), Error> {
        let node = self.node(id).ok_or(Error::Structure)?;
        self.bound.nodes[node].scroll_y = y;
        Ok(())
    }
    /// A line of this colour under an element, instead of its border: the colour of a
    /// sheet, of a folder. A few in a window; one that is too many has none.
    pub fn underline(&mut self, id: u32, color: u32) {
        let Some(at) = self.node(id) else { return };
        let length = usize::from(self.bound.decoration_len);
        let node = self.bound.nodes[at];
        if length == self.bound.decorations.len() {
            return;
        }
        // Every state has a style of its own, which all elements of a kind share. The one
        // that this element has now becomes its only one.
        let own = node.state_styles[usize::from(node.state >> 1 & 7).saturating_sub(1)];
        let selected = node.state & state::SELECTED != 0 && own != NO_STATE_STYLE;
        let mut style = if selected {
            self.bound.state_styles[usize::from(own)]
        } else {
            node.style
        };
        let line = Decoration {
            border_width: 3,
            border_sides: 4,
            border_color: 0xff00_0000 | color,
            border_token: 0,
            border_current_color: false,
            ..self.bound.decoration(style)
        };
        self.bound.decorations[length] = line;
        self.bound.decoration_len += 1;
        style.decoration = length as u8;
        // The border at both ends is gone, so there has to be room without it.
        style.padding = style.padding.max(5);
        let node = &mut self.bound.nodes[at];
        (node.style, node.narrow) = (style, style);
        node.state_styles.fill(NO_STATE_STYLE);
    }
    pub fn arrange(&mut self, (width, height): (u32, u32)) -> Result<(), Error> {
        let (layout, workspace) = (&mut self.layout, &mut self.workspace);
        Layout::compute_in(&self.bound, width, height, workspace, layout)
    }
    fn node(&self, id: u32) -> Option<usize> {
        let nodes = &self.bound.nodes[..usize::from(self.bound.len)];
        nodes.iter().position(|n| n.id == id)
    }
    /// The place inside an element, for a picture that is to fill it. Empty for one that
    /// is hidden.
    pub fn room(&self, id: u32) -> Rect {
        self.node(id).map_or(Rect::default(), |node| {
            let style = self.layout.style(&self.bound, node);
            let bounds = self.layout.nodes[node].bounds;
            bounds.inset(self.bound.insets(style))
        })
    }
    /// The rows of a list that `encode` is going to ask for.
    pub fn rows(&self, list: u32) -> Result<Rows, Error> {
        let node = self.node(list).ok_or(Error::Structure)?;
        let range = requested(&self.bound, &self.layout, node)?;
        let config = usize::from(self.bound.nodes[node].value);
        Ok(Rows {
            range: range.first..range.first + range.count,
            scroll: range.scroll,
            row: self.bound.lists[config].item_height.into(),
            height: self.room(list).height,
        })
    }
    /// A text that is wider than its place ends in an ellipsis.
    pub fn shorten(&mut self, id: u32) {
        if let Some(node) = self.node(id) {
            self.layout.shorten(&mut self.bound, node);
        }
    }
    /// Show a line with its caret in sight. The answer is the first byte of what is seen:
    /// a press on the line counts from there.
    pub fn write(&mut self, line: &Line<'_>) -> Result<usize, Error> {
        let shown = |at: &usize| !self.layout.nodes[*at].hidden;
        let Some(at) = self.node(line.id).filter(shown) else {
            return Ok(0);
        };
        let size = self.layout.style(&self.bound, at).font_size;
        let width = self.room(line.id).width;
        let caret = line.text.floor_char_boundary(line.caret);
        let (before, after) = line.text.split_at(caret);
        let start = before.rfind('\n').map_or(0, |n| n + 1);
        let end = after.find('\n').map_or(line.text.len(), |n| caret + n);
        let text = &line.text[start..end];
        let left = line.left.saturating_sub(start);
        let left = text_area::line_left(text, caret - start, left, size, width);
        // A frame has little room for text, so what is beyond the edge stays out of it.
        let edge = text_area::x_of(text, left, size) + width as i32;
        let end = text_area::boundaries(text, size)
            .find(|(at, x)| *at > left && *x > edge)
            .map_or(text.len(), |(at, _)| at);
        let shown = &text[left..end];
        self.bound.set_text(at, shown)?;
        let place = |byte: usize| {
            let byte = byte.saturating_sub(start + left).min(shown.len());
            shown.floor_char_boundary(byte)
        };
        let node = &mut self.bound.nodes[at];
        // It is all of it: there is no strip that shows a position.
        node.value = 10_001;
        node.scroll_y = text_area::pack(place(caret), place(line.anchor), line.shows_caret);
        Ok(start + left)
    }
    pub fn write_field(&mut self, field: &mut Field, shows_caret: bool) -> Result<(), Error> {
        let (text, anchor, caret) = field.seen();
        field.left = self.write(&Line {
            id: field.id,
            text: &text,
            anchor,
            caret,
            left: field.left,
            shows_caret,
        })?;
        Ok(())
    }
    /// Last the rows, which have their names only now, so the focus comes after them, and
    /// then the open menus on top of everything: at the element that opened them, or at a
    /// place of the window, `at`.
    ///
    /// A window with very little room has none for a menu. Close it then and try again.
    pub fn encode(
        &mut self,
        open: &menu::State,
        data: &(impl Tree + Items),
        focus: u32,
        at: Option<Rect>,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        realize(&self.bound, &self.layout, data, &mut self.full)?;
        self.full.set_focus(focus);
        let window = self.layout.viewport;
        let (layout, workspace) = (&mut self.layout, &mut self.workspace);
        Layout::compute_in(&self.full, window.width, window.height, workspace, layout)?;
        let at = at.unwrap_or_else(|| open.place(&self.full, &self.layout));
        open.show_at(data, &mut self.full, window, at)?;
        self.full.encode(out)
    }
}

#[test]
fn a_long_text_is_divided_between_words() {
    assert_eq!(
        part("  short\nand two lines "),
        ("short\nand two lines", "")
    );
    let text = "zażółć gęślą jaźń ".repeat(20);
    let (first, rest) = part(&text);
    assert!(first.len() <= MAX_LEAF_TEXT && first.len() > MAX_LEAF_TEXT - 16);
    assert!(text.starts_with(first) && text.trim_end().ends_with(rest));
    assert_eq!(first.split(' ').count() + rest.split(' ').count(), 60);
    let word = "ą".repeat(200);
    assert_eq!(part(&word).0.len(), MAX_LEAF_TEXT);
}
