//! A view with menus. `osaiku_runtime::packaged::PackagedView` is enough for a
//! window without them. A menu needs the bound view and its layout, to know
//! where its title is.
use alloc::boxed::Box;
use osaiku_ui::{
    language::Domain,
    layout::{Layout, Rect, Workspace},
    menu::{self, Tree},
    symbol, Bindings, Document, Error,
};

pub struct View {
    template: Box<Document>,
    bound: Box<Document>,
    layout: Box<Layout>,
    workspace: Box<Workspace>,
}
impl View {
    /// `template` is the `NAME.ui.bin` that the build script made.
    pub fn new(template: &[u8]) -> Self {
        let mut view = Self {
            template: Box::new(Document::EMPTY),
            bound: Box::new(Document::EMPTY),
            layout: Box::new(Layout::EMPTY),
            workspace: Box::new(Workspace::EMPTY),
        };
        Document::decode_into(template, &mut view.template).expect("a view of this SDK");
        view
    }
    /// First put the values into the view and lay it out. `prepare` can then
    /// see how much room there is, see [`View::room`].
    pub fn bind(
        &mut self,
        data: &impl Bindings,
        words: Domain,
        focus: u32,
        (width, height): (u32, u32),
    ) -> Result<(), Error> {
        self.template
            .bind_into(&words.localized(data), &mut self.bound)?;
        self.bound.set_focus(focus);
        Layout::compute_in(
            &self.bound,
            width,
            height,
            &mut self.workspace,
            &mut self.layout,
        )
    }
    /// The place inside an element, for a picture that is to fill it.
    pub fn room(&self, id: &str) -> Rect {
        let nodes = &self.bound.nodes[..self.bound.len as usize];
        let node = nodes.iter().position(|n| n.id == symbol(id));
        node.map_or(Rect::default(), |node| {
            let style = self.layout.style(&self.bound, node);
            let bounds = self.layout.nodes[node].bounds;
            bounds.inset(self.bound.insets(style))
        })
    }
    /// Last the open menus, on top of everything.
    pub fn encode(
        &mut self,
        open: &menu::State,
        menus: &impl Tree,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        open.show(menus, &mut self.bound, &self.layout)?;
        self.bound.encode(out)
    }
}
