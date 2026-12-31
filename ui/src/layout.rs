use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
impl Rect {
    pub fn intersect(self, other: Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= x || bottom <= y {
            return Self::default();
        }
        Self {
            x,
            y,
            width: right.abs_diff(x),
            height: bottom.abs_diff(y),
        }
    }
    pub fn right(self) -> i32 {
        self.x.saturating_add(self.width as i32)
    }
    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.height as i32)
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    /// The rectangle inside `[top, right, bottom, left]` insets, as returned by
    /// `Document::insets`; empty rather than inverted when they overlap.
    pub fn inset(self, [top, right, bottom, left]: [u32; 4]) -> Self {
        Self {
            x: self.x.saturating_add(left as i32),
            y: self.y.saturating_add(top as i32),
            width: self.width.saturating_sub(left + right),
            height: self.height.saturating_sub(top + bottom),
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Placed {
    pub bounds: Rect,
    pub clip: Rect,
    pub content_height: u32,
    pub scroll_y: u32,
    pub hidden: bool,
    pub disabled: bool,
}
#[derive(Clone, Debug)]
pub struct Layout {
    pub nodes: [Placed; MAX_NODES],
    pub len: usize,
    pub viewport: Rect,
}
/// A host-owned viewport for a direct child of a recipe's root. This is useful
/// for native window chrome and content slots; descendants still use the normal
/// CSS layout. Rectangles are local to the host, never framebuffer addresses.
#[derive(Clone, Copy, Debug)]
pub struct HostSlot {
    pub id: u32,
    pub bounds: Rect,
}
/// Per-computation scratch, not retained with the scene. Parent indices precede
/// children in a validated recipe, even when subtrees are not contiguous.
struct Measurements {
    first: [u16; MAX_NODES],
    next: [u16; MAX_NODES],
    height: [u32; MAX_NODES],
}
impl Measurements {
    const EMPTY: Self = Self {
        first: [NONE; MAX_NODES],
        next: [NONE; MAX_NODES],
        height: [0; MAX_NODES],
    };
    fn new(view: &Document, width: u32, slots: &[HostSlot]) -> Self {
        let mut result = Self::EMPTY;
        result.prepare(view, width, slots);
        result
    }
    fn prepare(&mut self, view: &Document, width: u32, slots: &[HostSlot]) {
        self.first.fill(NONE);
        self.next.fill(NONE);
        self.height.fill(0);
        for i in (1..view.len as usize).rev() {
            let parent = view.nodes[i].parent as usize;
            self.next[i] = self.first[parent];
            self.first[parent] = i as u16;
        }
        // Style breakpoints follow the viewport and most text has a single line:
        // intrinsic height does not depend on assigned width, except for a wrapping
        // row's and a wrapping text's. Widths follow from styles and texts alone, so
        // theirs are known before any height is.
        for i in (0..view.len as usize).rev() {
            let n = &view.nodes[i];
            let s = view.resolved_style(i, width);
            let [top, _, bottom, _] = view.insets(s);
            self.height[i] = if n.kind == Kind::Template {
                0
            } else if s.height != u16::MAX {
                s.height as u32
            } else if n.kind == Kind::VirtualList {
                let list = view.lists[n.value as usize];
                // One that takes what is left needs a row, any other one all.
                let rows = if s.grow { 1 } else { list.total };
                rows * u32::from(list.item_height) + top + bottom
            } else if !n.kind.container() {
                match n.kind {
                    Kind::Chart => 120,
                    Kind::Separator => 1,
                    Kind::ValueBar => 16,
                    Kind::Slider => 18,
                    Kind::Switch => 24,
                    // Four lines unless CSS gives the area a height or growth.
                    Kind::TextArea => crate::text_area::line_height(s.font_size) * 4 + top + bottom,
                    Kind::Text if view.decoration(s).wraps() => {
                        let [_, right, _, left] = view.insets(s);
                        let inner = self
                            .assigned_width(view, i, width, slots)
                            .saturating_sub(left + right);
                        let lines = font::Lines::new(view.text_of(i), s.font_size, inner).count();
                        lines as u32 * crate::text_area::line_height(s.font_size) + top + bottom
                    }
                    Kind::Button if n.icon().is_some() => icon_side(s.font_size) + top + bottom,
                    _ => s.font_size as u32 + top + bottom,
                }
            } else if s.direction == ROW_WRAP {
                let [_, right, _, left] = view.insets(s);
                let inner = self
                    .assigned_width(view, i, width, slots)
                    .saturating_sub(left + right);
                self.wrapped_height(view, i, s, inner, width) + top + bottom
            } else {
                let mut count = 0u32;
                let mut content = 0;
                for child in self.children(i) {
                    if out_of_flow(&view.nodes[child]) {
                        continue;
                    }
                    count += 1;
                    content = if s.direction == 1 {
                        content.max(self.height[child])
                    } else {
                        content + self.height[child]
                    };
                }
                if s.direction == 0 {
                    content += count.saturating_sub(1) * s.gap as u32;
                }
                content + top + bottom
            };
        }
    }
    /// The width of a node's content and insets in a `viewport` this wide:
    /// its text, or its children side by side or one above the other. Widths
    /// that follow the parent count as what they hold.
    fn natural_width(&self, view: &Document, i: usize, viewport: u32) -> u32 {
        let n = &view.nodes[i];
        let s = view.resolved_style(i, viewport);
        if (0..FIT_WIDTH).contains(&s.width) {
            return s.width as u32;
        }
        let [_, right, _, left] = view.insets(s);
        let content = if n.kind.container() {
            let children = self.children(i).filter(|c| !out_of_flow(&view.nodes[*c]));
            let widths = children.map(|child| self.natural_width(view, child, viewport));
            if s.direction != 0 {
                let (sum, count) = widths.fold((0, 0u32), |(sum, count), w| (sum + w, count + 1));
                sum + count.saturating_sub(1) * u32::from(s.gap)
            } else {
                widths.max().unwrap_or(0)
            }
        } else if matches!(n.kind, Kind::Text | Kind::Button | Kind::Cell) {
            // Semibold text is drawn twice, a pixel apart.
            let words = font::ui_font_text_width(view.text_of(i), s.font_size)
                + u32::from(view.decoration(s).semibold());
            match n.icon() {
                Some(_) if n.icon_alone() || words == 0 => icon_side(s.font_size),
                Some(_) => icon_side(s.font_size) + icon_gap(s.font_size) + words,
                None => words,
            }
        } else {
            0
        };
        content + left + right
    }
    fn children(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.from((self.first[i] != NONE).then_some(self.first[i] as usize))
    }
    /// `child` and its later siblings.
    fn from(&self, child: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        core::iter::successors(child, |i| {
            (self.next[*i] != NONE).then_some(self.next[*i] as usize)
        })
    }
    /// The width of child `i`, whose style is `s`, in a parent this wide.
    fn child_width(
        &self,
        view: &Document,
        i: usize,
        s: Style,
        available: u32,
        viewport: u32,
    ) -> u32 {
        match s.width {
            FIT_WIDTH => self.natural_width(view, i, viewport).min(available),
            i16::MAX => available,
            n if n < 0 => available * u32::from(n.unsigned_abs()) / 100,
            n => n as u32,
        }
    }
    /// How row `i`, this wide, shares its width among its children.
    fn row_shares(&self, view: &Document, i: usize, s: Style, inner: u32, viewport: u32) -> Shares {
        let (mut count, mut autos, mut fixed, mut giving) = (0u32, 0u32, 0, 0);
        for child in self.children(i) {
            if out_of_flow(&view.nodes[child]) {
                continue;
            }
            count += 1;
            let cs = view.resolved_style(child, viewport);
            if cs.width == i16::MAX {
                autos += 1;
            } else {
                let width = self.child_width(view, child, cs, inner, viewport);
                fixed += width;
                giving += if cs.shrink { width } else { 0 };
            }
        }
        let taken = fixed + count.saturating_sub(1) * u32::from(s.gap);
        Shares {
            auto: inner.saturating_sub(taken) / autos.max(1),
            giving,
            left: giving.saturating_sub(taken.saturating_sub(inner)),
        }
    }
    /// The width of a child of a wrapping row: without one of its own it is as
    /// wide as its content, since no line has a rest to share.
    fn wrapped_width(&self, view: &Document, i: usize, s: Style, inner: u32, viewport: u32) -> u32 {
        let width = if s.width == i16::MAX {
            FIT_WIDTH
        } else {
            s.width
        };
        self.child_width(view, i, Style { width, ..s }, inner, viewport)
    }
    /// The line of a wrapping row that starts with `first`: the child that
    /// starts the next one, and the height of the tallest.
    fn line(
        &self,
        view: &Document,
        first: Option<usize>,
        s: Style,
        inner: u32,
        viewport: u32,
    ) -> (Option<usize>, u32) {
        let (mut used, mut height) = (None, 0);
        for child in self.from(first) {
            if out_of_flow(&view.nodes[child]) {
                continue;
            }
            let cs = view.resolved_style(child, viewport);
            let width = self.wrapped_width(view, child, cs, inner, viewport);
            let end = used.map_or(width, |used: u32| used + u32::from(s.gap) + width);
            if used.is_some() && end > inner {
                return (Some(child), height);
            }
            used = Some(end);
            height = height.max(self.height[child]);
        }
        (None, height)
    }
    fn wrapped_height(
        &self,
        view: &Document,
        i: usize,
        s: Style,
        inner: u32,
        viewport: u32,
    ) -> u32 {
        let mut total = 0;
        let mut next = self.children(i).next();
        while next.is_some() {
            let (after, height) = self.line(view, next, s, inner, viewport);
            total += height + if after.is_some() { s.gap.into() } else { 0 };
            next = after;
        }
        total
    }
    /// The width `Layout::place` gives node `i`. A row of a virtual list counts
    /// with the track of its scroll bar, so that it is never measured wider
    /// than it is placed.
    fn assigned_width(&self, view: &Document, i: usize, viewport: u32, slots: &[HostSlot]) -> u32 {
        let node = &view.nodes[i];
        if node.parent == NONE {
            return viewport;
        }
        if let Some(slot) = slots.iter().find(|slot| slot.id == node.id) {
            return slot.bounds.width;
        }
        let s = view.resolved_style(i, viewport);
        if node.kind == Kind::Popup {
            return self.popup_width(view, i, s, viewport);
        }
        let parent = node.parent as usize;
        let ps = view.resolved_style(parent, viewport);
        let [_, right, _, left] = view.insets(ps);
        let inner = self
            .assigned_width(view, parent, viewport, slots)
            .saturating_sub(left + right);
        if view.nodes[parent].kind == Kind::VirtualList {
            return inner.saturating_sub(8);
        }
        match ps.direction {
            1 if s.width == i16::MAX || s.shrink => {
                let shares = self.row_shares(view, parent, ps, inner, viewport);
                shares.width(s, self.child_width(view, i, s, inner, viewport))
            }
            ROW_WRAP => self.wrapped_width(view, i, s, inner, viewport),
            _ => self.child_width(view, i, s, inner, viewport),
        }
    }
    /// A popup's width: its own, or 240 px, within the viewport.
    fn popup_width(&self, view: &Document, i: usize, s: Style, viewport: u32) -> u32 {
        match s.width {
            i16::MAX => 240,
            _ => self.child_width(view, i, s, viewport, viewport),
        }
        .min(viewport)
    }
}
const _: () = assert!(core::mem::size_of::<Measurements>() <= 2048);

/// What the children of a row get of its width.
#[derive(Clone, Copy, Default)]
struct Shares {
    /// A child without a width of its own.
    auto: u32,
    /// The widths of the children that give way (`flex-shrink: 1`), together,
    /// and what the others and the gaps leave of that.
    giving: u32,
    left: u32,
}
impl Shares {
    /// The width of a child with style `s` that would take `own` pixels.
    fn width(self, s: Style, own: u32) -> u32 {
        if s.width == i16::MAX {
            self.auto
        } else if s.shrink && self.left < self.giving {
            // Each gives in proportion to its width; rounded down, so that
            // together they fit.
            (u64::from(own) * u64::from(self.left) / u64::from(self.giving)) as u32
        } else {
            own
        }
    }
}

/// Reusable layout scratch for hosts with small stacks. Keep it in the same
/// guarded allocation as the layout; scenes borrow only the finished layout.
/// Preparing in place avoids retaining these arrays above recursive placement.
pub struct Workspace {
    measurements: Measurements,
    scroll: [u32; MAX_NODES],
}
impl Workspace {
    pub const EMPTY: Self = Self {
        measurements: Measurements::EMPTY,
        scroll: [0; MAX_NODES],
    };
}
const _: () = assert!(core::mem::size_of::<Workspace>() <= 3072);

/// The picture of a button beside its words, and the space between them.
pub(crate) fn icon_side(font: u16) -> u32 {
    u32::from(font) * 5 / 4
}
pub(crate) fn icon_gap(font: u16) -> u32 {
    u32::from(font) / 2
}
/// Hidden nodes and popups take no space in their parent's flow.
fn out_of_flow(n: &Node) -> bool {
    n.state & state::HIDDEN != 0 || n.kind == Kind::Popup
}

impl Layout {
    /// End the text of node `i` with an ellipsis if it is wider than its place,
    /// by a layout of this same bound view. The place must not follow the text
    /// (`width: fit-content` does): then the layout stays right. True when the
    /// text has changed.
    pub fn shorten(&self, view: &mut Document, i: usize) -> bool {
        const DOTS: &str = "…";
        if self.nodes[i].hidden {
            return false;
        }
        let style = self.style(view, i);
        // Semibold text is drawn twice, a pixel apart.
        let bold = u32::from(view.decoration(style).semibold());
        let room = self.nodes[i].bounds.inset(view.insets(style)).width;
        let end = |text: &str, room: u32| {
            room.checked_sub(bold).map_or(0, |room| {
                font::ui_font_text_end(text, style.font_size, room)
            })
        };
        let text = view.text_of(i);
        if end(text, room) == text.len() {
            return false;
        }
        // Side by side the two may be a pixel wider than one by one.
        let room = room.saturating_sub(font::ui_font_text_width(DOTS, style.font_size) + 1);
        let mut most = text.len().min(MAX_LEAF_TEXT - DOTS.len());
        while !text.is_char_boundary(most) {
            most -= 1;
        }
        let kept = text[..end(&text[..most], room)].trim_end();
        if kept.chars().count() < 3 {
            // The dots would take the room of what little there is.
            return false;
        }
        let mut short = [0; MAX_LEAF_TEXT];
        let len = kept.len() + DOTS.len();
        short[..kept.len()].copy_from_slice(kept.as_bytes());
        short[kept.len()..len].copy_from_slice(DOTS.as_bytes());
        // Without room for the shorter text the edge cuts it.
        core::str::from_utf8(&short[..len]).is_ok_and(|short| view.set_text(i, short).is_ok())
    }
    /// Application-owned workspace; initialize statically to avoid copying a
    /// complete layout through a small userspace stack.
    pub const EMPTY: Self = Self {
        nodes: [Placed {
            bounds: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            clip: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            content_height: 0,
            scroll_y: 0,
            hidden: false,
            disabled: false,
        }; MAX_NODES],
        len: 0,
        viewport: Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        },
    };
    /// Lay out a complete set of host slots. Reject ambiguous, missing, nested
    /// or overflowing placements before returning a scene. Paint, input and
    /// semantics consume the same clipped result, including inherited states.
    pub fn in_slots(
        view: &Document,
        width: u32,
        height: u32,
        slots: &[HostSlot],
    ) -> Result<Self, Error> {
        view.validate()?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(Error::Limit);
        }
        let viewport = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        let mut seen = [false; MAX_NODES];
        for slot in slots {
            let i = view.nodes[..view.len as usize]
                .iter()
                .position(|n| n.id == slot.id)
                .ok_or(Error::Structure)?;
            let r = slot.bounds;
            if i == 0 || view.nodes[i].parent != 0 || seen[i] {
                return Err(Error::Structure);
            }
            if r.x < 0
                || r.y < 0
                || r.width > width
                || r.height > height
                || r.right() > width as i32
                || r.bottom() > height as i32
            {
                return Err(Error::Limit);
            }
            seen[i] = true;
        }
        if (1..view.len as usize).any(|i| view.nodes[i].parent == 0 && !seen[i]) {
            return Err(Error::Structure);
        }
        let mut result = Self {
            nodes: [Placed::default(); MAX_NODES],
            len: view.len as usize,
            viewport,
        };
        let root = view.nodes[0];
        let hidden = root.state & state::HIDDEN != 0;
        let disabled = root.state & state::DISABLED != 0;
        result.nodes[0] = Placed {
            bounds: viewport,
            clip: viewport,
            hidden,
            disabled,
            ..Placed::default()
        };
        let measurements = Measurements::new(view, width, slots);
        let mut scroll = [0; MAX_NODES];
        for (offset, node) in scroll.iter_mut().zip(view.nodes.iter()) {
            *offset = node.scroll_y;
        }
        for slot in slots {
            let i = view.nodes[..view.len as usize]
                .iter()
                .position(|n| n.id == slot.id)
                .ok_or(Error::Structure)?;
            result.place(
                view,
                &measurements,
                i,
                slot.bounds,
                slot.bounds,
                &scroll,
                hidden,
                disabled,
            );
        }
        Ok(result)
    }
    pub fn compute(
        view: &Document,
        width: u32,
        height: u32,
        scroll: &[u32; MAX_NODES],
    ) -> Result<Self, Error> {
        let mut result = Self::EMPTY;
        Self::compute_into(view, width, height, scroll, &mut result)?;
        Ok(result)
    }
    /// Validate before changing the caller-owned layout. The returned scene
    /// can borrow this storage instead of returning another large value.
    pub fn compute_into(
        view: &Document,
        width: u32,
        height: u32,
        scroll: &[u32; MAX_NODES],
        result: &mut Self,
    ) -> Result<(), Error> {
        let mut measurements = Measurements::EMPTY;
        Self::compute_prepared(view, width, height, scroll, &mut measurements, result)
    }
    /// Use the document's scroll offsets and caller-owned scratch. No
    /// node-sized temporary is placed on the caller's native stack.
    pub fn compute_in(
        view: &Document,
        width: u32,
        height: u32,
        workspace: &mut Workspace,
        result: &mut Self,
    ) -> Result<(), Error> {
        for (offset, node) in workspace.scroll.iter_mut().zip(view.nodes.iter()) {
            *offset = node.scroll_y;
        }
        Self::compute_prepared(
            view,
            width,
            height,
            &workspace.scroll,
            &mut workspace.measurements,
            result,
        )
    }
    fn compute_prepared(
        view: &Document,
        width: u32,
        height: u32,
        scroll: &[u32; MAX_NODES],
        measurements: &mut Measurements,
        result: &mut Self,
    ) -> Result<(), Error> {
        view.validate()?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(Error::Limit);
        }
        let viewport = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        result.nodes.fill(Placed::default());
        result.len = view.len as usize;
        result.viewport = viewport;
        measurements.prepare(view, width, &[]);
        result.place(
            view,
            measurements,
            0,
            viewport,
            viewport,
            scroll,
            false,
            false,
        );
        Ok(())
    }
    pub fn style(&self, view: &Document, i: usize) -> Style {
        view.resolved_style(i, self.viewport.width)
    }

    #[allow(clippy::too_many_arguments)]
    fn place(
        &mut self,
        view: &Document,
        measurements: &Measurements,
        i: usize,
        bounds: Rect,
        clip: Rect,
        scroll: &[u32; MAX_NODES],
        parent_hidden: bool,
        parent_disabled: bool,
    ) {
        let n = &view.nodes[i];
        let s = self.style(view, i);
        let hidden = parent_hidden || n.state & state::HIDDEN != 0 || n.kind == Kind::Template;
        let disabled = parent_disabled || n.state & state::DISABLED != 0;
        let inner = bounds.inset(view.insets(s));
        if n.kind == Kind::VirtualList {
            let content_height = view.lists[n.value as usize].total
                * u32::from(view.lists[n.value as usize].item_height);
            let scroll_y = scroll[i].min(content_height.saturating_sub(inner.height));
            self.nodes[i] = Placed {
                bounds,
                clip: if hidden {
                    Rect::default()
                } else {
                    bounds.intersect(clip)
                },
                content_height,
                scroll_y,
                hidden,
                disabled,
            };
            // Reserve the same eight-pixel track that Scene::scrollbar takes;
            // row text and actions must never sit underneath the scrollbar.
            let rows = Rect {
                width: inner.width.saturating_sub(
                    if content_height > inner.height && inner.width >= 8 {
                        8
                    } else {
                        0
                    },
                ),
                ..inner
            };
            let child_clip = clip.intersect(rows);
            for (slot, child) in measurements.children(i).enumerate() {
                let y = inner.y
                    + ((view.lists[n.value as usize].first + slot as u32)
                        * u32::from(view.lists[n.value as usize].item_height))
                        as i32
                    - scroll_y as i32;
                self.place(
                    view,
                    measurements,
                    child,
                    Rect {
                        x: inner.x,
                        y,
                        width: rows.width,
                        height: u32::from(view.lists[n.value as usize].item_height),
                    },
                    child_clip,
                    scroll,
                    hidden,
                    disabled,
                );
            }
            return;
        }
        let viewport = self.viewport.width;
        let mut count = 0;
        let mut content_height = 0;
        let mut growing = 0;
        let mut fixed_height = 0;
        for child in measurements.children(i) {
            if out_of_flow(&view.nodes[child]) {
                continue;
            }
            count += 1;
            let cs = self.style(view, child);
            let h = measurements.height[child];
            if cs.grow {
                growing += 1;
            } else {
                fixed_height += h;
            }
            if s.direction == 1 {
                content_height = content_height.max(h);
            } else {
                content_height += h;
            }
        }
        let gaps = (count as u32).saturating_sub(1) * s.gap as u32;
        if s.direction == 0 {
            content_height += gaps;
        } else if s.direction == ROW_WRAP {
            content_height = measurements.wrapped_height(view, i, s, inner.width, viewport);
        }
        let grown_height =
            inner.height.saturating_sub(fixed_height + gaps) / (growing as u32).max(1);
        if s.direction == 0 && growing != 0 {
            content_height = fixed_height + gaps;
            for child in measurements.children(i) {
                if !out_of_flow(&view.nodes[child]) && self.style(view, child).grow {
                    let minimum = if self.style(view, child).overflow == 0 {
                        measurements.height[child]
                    } else {
                        0
                    };
                    content_height += grown_height.max(minimum);
                }
            }
        }
        let scroll_y = if s.overflow == 2 {
            scroll[i].min(content_height.saturating_sub(inner.height))
        } else {
            0
        };
        self.nodes[i] = Placed {
            bounds,
            clip: if hidden {
                Rect::default()
            } else {
                bounds.intersect(clip)
            },
            content_height,
            scroll_y,
            hidden,
            disabled,
        };
        let child_clip = if s.overflow != 0 {
            clip.intersect(inner)
        } else {
            clip
        };
        let shares = if s.direction == 1 {
            measurements.row_shares(view, i, s, inner.width, viewport)
        } else {
            Shares::default()
        };
        // A wrapping row goes on line by line: where the next one starts, and
        // how tall this one is.
        let line = |first: Option<usize>| measurements.line(view, first, s, inner.width, viewport);
        let (mut next, mut across) = if s.direction == ROW_WRAP {
            line(measurements.children(i).next())
        } else {
            (None, inner.height)
        };
        let align_items = view.decoration(s).align_items;
        let mut x = inner.x;
        let mut y = inner.y - scroll_y as i32;
        for child in measurements.children(i) {
            if view.nodes[child].kind == Kind::Popup {
                continue;
            }
            if next == Some(child) {
                x = inner.x;
                y += across as i32 + s.gap as i32;
                (next, across) = line(next);
            }
            let cs = self.style(view, child);
            let w = match s.direction {
                1 => shares.width(
                    cs,
                    measurements.child_width(view, child, cs, inner.width, viewport),
                ),
                ROW_WRAP => measurements.wrapped_width(view, child, cs, inner.width, viewport),
                _ => measurements.child_width(view, child, cs, inner.width, viewport),
            };
            let h = if s.direction == 0 && cs.grow {
                grown_height.max(if cs.overflow == 0 {
                    measurements.height[child]
                } else {
                    0
                })
            } else {
                measurements.height[child]
            };
            // A row places children on its vertical axis; the compiler admits
            // only start/stretch for columns, whose children span the width.
            let (h, offset) = match (s.direction, align_items) {
                (1.., 1) => (h, across.saturating_sub(h) / 2),
                (1.., 2) => (h, across.saturating_sub(h)),
                (1.., 3) if cs.height == u16::MAX => (across, 0),
                _ => (h, 0),
            };
            self.place(
                view,
                measurements,
                child,
                Rect {
                    x,
                    y: y + offset as i32,
                    width: w,
                    height: h,
                },
                child_clip,
                scroll,
                hidden,
                disabled,
            );
            if view.nodes[child].state & state::HIDDEN != 0 {
                continue;
            }
            if s.direction != 0 {
                x += w as i32 + s.gap as i32;
            } else {
                y += h as i32 + s.gap as i32;
            }
        }
        // Popups last: they float above their siblings at their anchors.
        for child in measurements.children(i) {
            if view.nodes[child].kind == Kind::Popup {
                self.place_popup(view, measurements, child, scroll, hidden, disabled);
            }
        }
    }
    /// A popup is sized like a column (CSS width, or 240 px; its content's
    /// height) and placed at its anchor in viewport pixels. Like a desktop
    /// context menu it opens to the right of and below the point, or to the
    /// left of / above it when that side has no room, and always stays inside
    /// the viewport. Its clip is the viewport: no ancestor's overflow cuts it.
    fn place_popup(
        &mut self,
        view: &Document,
        measurements: &Measurements,
        i: usize,
        scroll: &[u32; MAX_NODES],
        parent_hidden: bool,
        parent_disabled: bool,
    ) {
        let viewport = self.viewport;
        let s = self.style(view, i);
        let width = measurements.popup_width(view, i, s, viewport.width);
        let height = measurements.height[i].min(viewport.height);
        let (ax, ay) = view.nodes[i].popup_anchor().unwrap_or((0, 0));
        let fit = |anchor: u32, size: u32, room: u32| -> i32 {
            let start = if anchor.saturating_add(size) <= room {
                anchor
            } else {
                anchor.saturating_sub(size)
            };
            start.min(room.saturating_sub(size)) as i32
        };
        let bounds = Rect {
            x: viewport.x + fit(ax, width, viewport.width),
            y: viewport.y + fit(ay, height, viewport.height),
            width,
            height,
        };
        self.place(
            view,
            measurements,
            i,
            bounds,
            viewport,
            scroll,
            parent_hidden,
            parent_disabled,
        );
        // Never scrolls: its scroll field is the anchor.
        self.nodes[i].scroll_y = 0;
    }
    /// The nearest popup that contains `index` (itself included), if any.
    pub fn popup_of(view: &Document, index: usize) -> Option<usize> {
        let mut current = index;
        for _ in 0..MAX_DEPTH {
            let n = view.nodes.get(current)?;
            if n.kind == Kind::Popup {
                return Some(current);
            }
            if n.parent == NONE {
                return None;
            }
            current = usize::from(n.parent);
        }
        None
    }
    /// Whether node `i` is a popup that is shown.
    pub fn is_open(&self, view: &Document, i: usize) -> bool {
        view.nodes[i].kind == Kind::Popup
            && !self.nodes[i].hidden
            && self.nodes[i].clip.width != 0
            && self.nodes[i].clip.height != 0
    }
    /// The topmost open popup with an action: it holds input, as a menu does.
    pub fn modal_popup(&self, view: &Document) -> Option<usize> {
        (0..self.len).rev().find(|i| {
            self.is_open(view, *i) && view.nodes[*i].action != 0 && !self.nodes[*i].disabled
        })
    }
    /// Whether popup `i` is a menu, which is to say that it has menu items.
    /// Several of them open at once are one tree: see [`crate::menu`].
    pub fn is_menu(view: &Document, i: usize) -> bool {
        let nodes = &view.nodes[..usize::from(view.len)];
        nodes.get(i).is_some_and(|n| n.kind == Kind::Popup)
            && nodes[i + 1..]
                .iter()
                .any(|n| n.kind == Kind::MenuItem && usize::from(n.parent) == i)
    }
    /// What a press outside every popup means while `modal` holds input. It
    /// closes the popup, and all of a menu tree at once. A press on a title of
    /// the menu bar goes to that title, so that one press opens its menu.
    fn outside(&self, view: &Document, modal: usize, x: i32, y: i32) -> usize {
        if !Self::is_menu(view, modal) {
            return modal;
        }
        let title = self
            .hit_beneath(view, x, y)
            .filter(|i| view.nodes[*i].role == Role::MenuTitle)
            .filter(|_| {
                // Not from beneath a dialog that a menu was opened on.
                (0..self.len).all(|i| {
                    !self.is_open(view, i) || view.nodes[i].action == 0 || Self::is_menu(view, i)
                })
            });
        title.unwrap_or_else(|| {
            (0..modal)
                .find(|i| self.is_open(view, *i) && Self::is_menu(view, *i))
                .unwrap_or(modal)
        })
    }
    /// Whether node `i` can have the keyboard while `modal` holds input: it is
    /// in that popup, or in another level of the same menu tree.
    pub fn held(view: &Document, modal: usize, i: usize) -> bool {
        i != modal
            && Self::popup_of(view, i).is_some_and(|p| {
                p == modal || (i != p && Self::is_menu(view, p) && Self::is_menu(view, modal))
            })
    }
    /// Whether (x, y) lies on an open popup, so nothing beneath it is hit.
    pub fn over_popup(&self, view: &Document, x: i32, y: i32) -> bool {
        (0..self.len).any(|i| self.is_open(view, i) && self.nodes[i].clip.contains(x, y))
    }
    /// Same clipped geometry as rendering and semantic enumeration. Open
    /// popups come first: a point on one hits only its items (its padding
    /// hits nothing). Elsewhere, while a popup with an action is open, that
    /// popup is the target: its action dismisses it, the press is consumed.
    /// Of an open menu tree it is the first level, or a title of the menu bar.
    pub fn hit(&self, view: &Document, x: i32, y: i32) -> Option<usize> {
        for p in (0..self.len).rev().filter(|p| self.is_open(view, *p)) {
            if self.nodes[p].clip.contains(x, y) {
                return (p + 1..self.len).rev().find(|i| {
                    Self::popup_of(view, *i) == Some(p) && self.actionable_at(view, *i, x, y)
                });
            }
        }
        if let Some(modal) = self.modal_popup(view) {
            return Some(self.outside(view, modal, x, y));
        }
        self.hit_beneath(view, x, y)
    }
    /// The element under (x, y) ignoring every popup, e.g. the row a second
    /// context click names while a menu is still open.
    pub fn hit_beneath(&self, view: &Document, x: i32, y: i32) -> Option<usize> {
        (0..self.len)
            .rev()
            .find(|i| Self::popup_of(view, *i).is_none() && self.actionable_at(view, *i, x, y))
    }
    fn actionable_at(&self, view: &Document, i: usize, x: i32, y: i32) -> bool {
        view.nodes[i].action != 0
            && !self.nodes[i].disabled
            && !self.nodes[i].hidden
            && self.nodes[i].clip.contains(x, y)
    }
    pub fn focus_next(
        &self,
        view: &Document,
        current: Option<usize>,
        backwards: bool,
    ) -> Option<usize> {
        let start = current.unwrap_or(if backwards { 0 } else { self.len - 1 });
        let modal = self.modal_popup(view);
        (1..=self.len)
            .map(|offset| {
                if backwards {
                    (start + self.len - offset) % self.len
                } else {
                    (start + offset) % self.len
                }
            })
            .find(|i| {
                view.nodes[*i].action != 0
                    // Sliders and image coordinates currently require the pointer.
                    && !matches!(view.nodes[*i].kind, Kind::Slider | Kind::Icon)
                    && !self.nodes[*i].hidden
                    && !self.nodes[*i].disabled
                    && self.nodes[*i].clip.width > 0
                    && self.nodes[*i].clip.height > 0
                    // An open menu keeps focus among its own items.
                    && modal.is_none_or(|m| *i != m && Self::popup_of(view, *i) == Some(m))
            })
    }
}

impl AsRef<Layout> for Layout {
    fn as_ref(&self) -> &Layout {
        self
    }
}
