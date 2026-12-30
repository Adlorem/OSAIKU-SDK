//! A view with menus and long lists. `osaiku_runtime::packaged::PackagedView` is
//! enough for a window without them. A menu needs the bound view and its layout,
//! to know where its title is, and a list, to know which rows are seen.
//!
//! The order matters: [`View::bind`], then look at [`View::room`] and
//! [`View::rows`] and get ready what they ask for, then [`View::encode`].
use alloc::boxed::Box;
use core::ops::Range;
use osaiku_ui::{
    language::Domain,
    layout::{Layout, Rect, Workspace},
    menu::{self, Tree},
    symbol,
    virtual_list::{realize, requested, Items},
    Bindings, Document, Error,
};

/// How long a list is, and how many pixels of it are above its upper edge.
pub struct List {
    pub id: &'static str,
    pub total: u32,
    pub scroll: u32,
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
    /// First put the values into the view and lay it out. Every list has to be in
    /// `lists`: one without a length is empty.
    pub fn bind(
        &mut self,
        data: &impl Bindings,
        words: Domain,
        lists: &[List],
        (width, height): (u32, u32),
    ) -> Result<(), Error> {
        self.template
            .bind_into(&words.localized(data), &mut self.bound)?;
        for list in lists {
            let node = self.node(list.id).ok_or(Error::Structure)?;
            let config = self.bound.nodes[node].value as usize;
            self.bound.lists[config].total = list.total;
            self.bound.nodes[node].scroll_y = list.scroll;
        }
        let (layout, workspace) = (&mut self.layout, &mut self.workspace);
        Layout::compute_in(&self.bound, width, height, workspace, layout)
    }
    fn node(&self, id: &str) -> Option<usize> {
        let nodes = &self.bound.nodes[..self.bound.len as usize];
        nodes.iter().position(|n| n.id == symbol(id))
    }
    /// The place inside an element, for a picture that is to fill it.
    pub fn room(&self, id: &str) -> Rect {
        self.node(id).map_or(Rect::default(), |node| {
            let style = self.layout.style(&self.bound, node);
            let bounds = self.layout.nodes[node].bounds;
            bounds.inset(self.bound.insets(style))
        })
    }
    /// The rows of a list that `encode` is going to ask for.
    pub fn rows(&self, id: &str) -> Result<Rows, Error> {
        let node = self.node(id).ok_or(Error::Structure)?;
        let range = requested(&self.bound, &self.layout, node)?;
        let config = self.bound.nodes[node].value as usize;
        Ok(Rows {
            range: range.first..range.first + range.count,
            scroll: range.scroll,
            row: self.bound.lists[config].item_height.into(),
            height: self.room(id).height,
        })
    }
    /// Last the rows, which have their names only now, so the focus comes after
    /// them, and then the open menus on top of everything.
    pub fn encode(
        &mut self,
        open: &menu::State,
        data: &(impl Tree + Items),
        focus: u32,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        realize(&self.bound, &self.layout, data, &mut self.full)?;
        self.full.set_focus(focus);
        let (width, height) = (self.layout.viewport.width, self.layout.viewport.height);
        let (layout, workspace) = (&mut self.layout, &mut self.workspace);
        Layout::compute_in(&self.full, width, height, workspace, layout)?;
        open.show(data, &mut self.full, &self.layout)?;
        self.full.encode(out)
    }
}
