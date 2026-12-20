//! Raster adapters implement these bounded primitives. They do not know app
//! labels, monitor offsets or metric types. Every operation carries its clip.
pub use crate::shape::RoundedShape;
use crate::{
    layout::{Layout, Rect},
    *,
};

pub trait Painter {
    /// Resolve authenticated package artwork at one exact size in desktop memory.
    fn package_icon(&mut self, _digest: [u8; 32], _at: Rect, _clip: Rect) -> bool {
        false
    }
    /// Coarse rejection before expanding a node into glyphs/chart segments.
    /// Painters still clip individual primitives to their exact coverage.
    fn visible(&self, _bounds: Rect) -> bool {
        true
    }
    /// RGB with independent coverage; adapters compose into retained alpha.
    fn fill_alpha(&mut self, rect: Rect, color: u32, alpha: u8, clip: Rect);
    fn fill(&mut self, rect: Rect, color: u32, clip: Rect) {
        self.fill_alpha(rect, color, 255, clip);
    }
    fn text(&mut self, rect: Rect, text: &str, size: u16, color: u32, clip: Rect);
    fn line(&mut self, from: (i32, i32), to: (i32, i32), color: u32, clip: Rect);
    /// Anti-aliased box with a uniform corner radius, clamped to half the
    /// shorter side. The default emits bounded `fill_alpha` rectangles; an
    /// override must produce the same coverage.
    fn fill_rounded(&mut self, rect: Rect, radius: u32, color: u32, alpha: u8, clip: Rect) {
        crate::shape::rounded(self, rect, radius, None, color, alpha, clip);
    }
    /// The border ring of the same box; `widths` are top, right, bottom, left.
    /// Inner corners follow the outer ones, as in CSS.
    fn stroke_rounded(
        &mut self,
        rect: Rect,
        radius: u32,
        widths: [u32; 4],
        color: u32,
        alpha: u8,
        clip: Rect,
    ) {
        crate::shape::rounded(self, rect, radius, Some(widths), color, alpha, clip);
    }
    /// The part `area` of a rounded box where an arc crosses every row. The
    /// default emits one `fill_alpha` per run of equal alpha; a recipe planner
    /// may keep `shape` and evaluate `RoundedShape::alpha` for each pixel when
    /// it composes, which gives the same pixels from one primitive.
    fn fill_shape(&mut self, area: Rect, shape: RoundedShape, color: u32, clip: Rect) {
        crate::shape::runs(self, area, shape, color, clip);
    }
    /// A pre-rasterized image at `at`, which has exactly its size. The default
    /// emits one `fill_alpha` per row run of equal pixels; a recipe planner may
    /// keep the image and compose its pixels later, with the same result.
    fn image(&mut self, at: Rect, image: &'static crate::image::Image, clip: Rect) {
        crate::image::runs(self, at, image, clip);
    }
    /// A pre-rasterized mask (a `tint-` image set) at `at`: each pixel's alpha,
    /// scaled by `alpha`, in `color`. Same contract as `image`.
    fn tinted_image(
        &mut self,
        at: Rect,
        image: &'static crate::image::Image,
        color: u32,
        alpha: u8,
        clip: Rect,
    ) {
        crate::image::tinted_runs(self, at, image, color, alpha, clip);
    }
    /// A picture (a `picture-` image set) at `at`: opaque, whatever its own
    /// alpha says. An adapter that keeps a window's surface marks its pixels
    /// with `image::PICTURE_ALPHA`; the others draw it as an image.
    fn picture(&mut self, at: Rect, image: &'static crate::image::Image, clip: Rect) {
        self.image(at, image, clip);
    }
}

/// A background, marker or bar: square corners keep the single rectangle
/// every adapter has always received.
fn fill_box(
    painter: &mut (impl Painter + ?Sized),
    rect: Rect,
    radius: u8,
    color: u32,
    alpha: u8,
    clip: Rect,
) {
    if radius == 0 {
        painter.fill_alpha(rect, color, alpha, clip);
    } else {
        painter.fill_rounded(rect, radius.into(), color, alpha, clip);
    }
}

/// Straight ARGB of `row` (0-based) of a vertical gradient spanning `rows`,
/// each channel interpolated with rounding. Every host that paints a gradient
/// (application bands, the compositor's desktop background) uses this.
pub fn vertical_gradient(top: u32, bottom: u32, row: u32, rows: u32) -> u32 {
    let span = rows.saturating_sub(1).max(1);
    let row = row.min(span);
    (0..4).fold(0, |color, channel| {
        let shift = channel * 8;
        let (from, to) = ((top >> shift) & 0xff, (bottom >> shift) & 0xff);
        let value = if to >= from {
            from + ((to - from) * row + span / 2) / span
        } else {
            from - ((from - to) * row + span / 2) / span
        };
        color | (value << shift)
    })
}

/// An opaque background preset, one `fill_box` per visible row, each clipped
/// to that row, so rounded corners keep exactly the coverage of a solid box.
fn fill_gradient(
    painter: &mut (impl Painter + ?Sized),
    rect: Rect,
    radius: u8,
    background: &appearance::Background,
    clip: Rect,
) {
    let visible = rect.intersect(clip);
    for y in visible.y..visible.y + visible.height as i32 {
        let color = vertical_gradient(
            background.top,
            background.bottom,
            (y - rect.y) as u32,
            rect.height,
        );
        let line = Rect {
            x: visible.x,
            y,
            width: visible.width,
            height: 1,
        };
        fill_box(painter, rect, radius, color, 255, line);
    }
}

/// Bound to a layout produced for this exact immutable recipe. Hosts must keep
/// the pair together through admission, rasterization and presentation.
pub struct Scene<'a, L = Layout> {
    view: &'a Document,
    layout: L,
    text_bindings: [(u32, &'a str); 8],
    text_binding_len: usize,
    theme: theme::Theme,
    /// The host's accent: an `appearance::ACCENTS` index plus one; 0 keeps
    /// the one the palette comes with. One byte keeps the scene small.
    accent: u8,
    images: &'a [crate::image::ImageSet],
}
pub struct Semantic<'a> {
    pub id: u32,
    pub parent: Option<u32>,
    pub kind: Kind,
    pub role: Role,
    pub text: &'a str,
    pub value: Option<u16>,
    pub series: &'a [Point],
    pub state: u8,
    pub action: u32,
    pub bounds: Rect,
    pub visible_bounds: Rect,
    pub clipped: bool,
}
/// A vertical scroll bar as the pointer takes it: wider than it looks. Only its
/// handle is painted ([`Scrollbar::handle`]), there is no track to see.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Scrollbar {
    pub track: Rect,
    pub thumb: Rect,
    pub maximum: u32,
}
/// The painted width of a scroll bar's handle, fully rounded, and the least
/// height it has however long the contents are.
pub const HANDLE_WIDTH: u32 = 4;
pub const HANDLE_LEAST: u32 = 24;
impl Scrollbar {
    /// The bar that takes the pointer in `track`, beside a viewport of its
    /// height that shows `extent` pixels from `scroll` on. None while all of
    /// them are in view.
    pub fn new(track: Rect, extent: u32, scroll: u32) -> Option<Self> {
        let maximum = extent.checked_sub(track.height).filter(|m| *m != 0)?;
        let height = (u64::from(track.height).pow(2) / u64::from(extent)) as u32;
        let height = height.clamp(HANDLE_LEAST.min(track.height), track.height);
        let travel = u64::from(track.height - height) * u64::from(scroll.min(maximum));
        Some(Self {
            track,
            thumb: Rect {
                y: track.y + (travel / u64::from(maximum)) as i32,
                height,
                ..track
            },
            maximum,
        })
    }
    /// What is painted: the middle of the thumb.
    pub fn handle(&self) -> Rect {
        let width = HANDLE_WIDTH.min(self.thumb.width);
        Rect {
            x: self.thumb.x + ((self.thumb.width - width) / 2) as i32,
            width,
            ..self.thumb
        }
    }
}
impl<'a> Scene<'a> {
    /// Use an already validated immutable publication layout.
    pub fn from_layout(view: &'a Document, layout: Layout) -> Result<Self, Error> {
        if layout.len != view.len as usize || layout.len > MAX_NODES {
            return Err(Error::Limit);
        }
        Ok(Self {
            view,
            layout,
            text_bindings: [(0, ""); 8],
            text_binding_len: 0,
            theme: theme::Theme::Dark,
            accent: 0,
            images: &[],
        })
    }
    /// Compose host-owned slots without creating a second paint/input layout.
    pub fn in_slots(
        view: &'a Document,
        width: u32,
        height: u32,
        slots: &[layout::HostSlot],
    ) -> Result<Self, Error> {
        Ok(Self {
            view,
            layout: Layout::in_slots(view, width, height, slots)?,
            text_bindings: [(0, ""); 8],
            text_binding_len: 0,
            theme: theme::Theme::Dark,
            accent: 0,
            images: &[],
        })
    }
    /// Native hosts use offsets from the immutable submitted recipe.
    pub fn from_document(view: &'a Document, width: u32, height: u32) -> Result<Self, Error> {
        let mut scroll = [0; MAX_NODES];
        for (offset, node) in scroll.iter_mut().zip(view.nodes.iter()) {
            *offset = node.scroll_y;
        }
        Self::new(view, width, height, &scroll)
    }
    pub fn new(
        view: &'a Document,
        width: u32,
        height: u32,
        scroll: &[u32; MAX_NODES],
    ) -> Result<Self, Error> {
        Ok(Self {
            view,
            layout: Layout::compute(view, width, height, scroll)?,
            text_bindings: [(0, ""); 8],
            text_binding_len: 0,
            theme: theme::Theme::Dark,
            accent: 0,
            images: &[],
        })
    }
}
impl<'a> Scene<'a, &'a Layout> {
    /// Compute in private caller-owned storage and retain a shared borrow of
    /// the exact recipe/layout pair for pixels, semantics and hit testing.
    pub fn prepare(
        view: &'a Document,
        width: u32,
        height: u32,
        workspace: &'a mut Layout,
    ) -> Result<Self, Error> {
        let mut scratch = layout::Workspace::EMPTY;
        Self::prepare_in(view, width, height, workspace, &mut scratch)
    }
    /// Prepare using reusable scratch as well as a retained layout. Native
    /// hosts should initialize both outside their small application stack.
    pub fn prepare_in(
        view: &'a Document,
        width: u32,
        height: u32,
        workspace: &'a mut Layout,
        scratch: &mut layout::Workspace,
    ) -> Result<Self, Error> {
        Layout::compute_in(view, width, height, scratch, workspace)?;
        Ok(Self {
            view,
            layout: workspace,
            text_bindings: [(0, ""); 8],
            text_binding_len: 0,
            theme: theme::Theme::Dark,
            accent: 0,
            images: &[],
        })
    }
}
impl<'a, L: AsRef<Layout>> Scene<'a, L> {
    /// Own an admitted layout allocation or borrow caller-owned storage.
    pub fn from_storage(view: &'a Document, layout: L) -> Result<Self, Error> {
        if layout.as_ref().len != view.len as usize || layout.as_ref().len > MAX_NODES {
            return Err(Error::Limit);
        }
        Ok(Self {
            view,
            layout,
            text_bindings: [(0, ""); 8],
            text_binding_len: 0,
            theme: theme::Theme::Dark,
            accent: 0,
            images: &[],
        })
    }
    /// Select the host's palette for this immutable frame. Layout and semantic
    /// identities stay unchanged; no global mutable renderer state is used.
    pub fn with_theme(mut self, theme: theme::Theme) -> Self {
        self.theme = theme;
        self
    }
    /// The accent chosen on the desktop (`appearance::ACCENTS`), in place of
    /// the one the palette comes with: `accent`, `selected` and `accent-fill`.
    pub fn with_accent(mut self, accent: Option<usize>) -> Self {
        self.accent = match accent {
            Some(a) if a < crate::appearance::ACCENTS.len() => a as u8 + 1,
            _ => 0,
        };
        self
    }
    fn color(&self, token: u8, literal: u32) -> u32 {
        let accent = self.accent.checked_sub(1).map(usize::from);
        self.theme.accented(token, literal, accent)
    }
    /// The host's images, found by a `ui-icon src` name. An icon whose name is
    /// missing, or whose smallest size does not fit, keeps the square mark.
    /// Under the light palette a set named `NAME.light`, when the host has
    /// one, replaces `NAME`: a one-colour glyph keeps its contrast on paper.
    pub fn with_images(mut self, images: &'a [crate::image::ImageSet]) -> Self {
        self.images = images;
        self
    }

    fn image_named(&self, name: &str) -> Option<&'a crate::image::ImageSet> {
        if name.is_empty() {
            return None;
        }
        let light = self.theme == theme::Theme::Light;
        self.images
            .iter()
            .find(|set| light && set.name.strip_suffix(".light") == Some(name))
            .or_else(|| self.images.iter().find(|set| set.name == name))
    }

    /// Bind immutable host text without copying a Document-sized recipe. The
    /// current single-line text subset has no text-dependent intrinsic metrics.
    /// Both paint and semantics read this same bounded binding; data is never
    /// interpreted as markup. Use Document::bind_into for transported updates.
    pub fn with_text_binding(mut self, binding: u32, text: &'a str) -> Result<Self, Error> {
        if text.len() > MAX_LEAF_TEXT {
            return Err(Error::Text);
        }
        if binding == 0
            || !self.view.nodes[..self.view.len as usize]
                .iter()
                .any(|n| n.bindings[0] == binding)
        {
            return Err(Error::Binding);
        }
        if self.text_bindings[..self.text_binding_len]
            .iter()
            .any(|(id, _)| *id == binding)
        {
            return Err(Error::Binding);
        }
        *self
            .text_bindings
            .get_mut(self.text_binding_len)
            .ok_or(Error::Limit)? = (binding, text);
        self.text_binding_len += 1;
        Ok(self)
    }
    fn text_of(&self, index: usize) -> &str {
        let binding = self.view.nodes[index].bindings[0];
        self.text_bindings[..self.text_binding_len]
            .iter()
            .find(|(id, _)| *id == binding)
            .map_or_else(|| self.view.text_of(index), |(_, text)| *text)
    }
    pub fn layout(&self) -> &Layout {
        self.layout.as_ref()
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<u32> {
        self.layout()
            .hit(self.view, x, y)
            .map(|i| self.view.nodes[i].id)
    }
    pub fn semantics(&self) -> impl Iterator<Item = Semantic<'_>> {
        (0..self.layout().len).map(|i| {
            let n = &self.view.nodes[i];
            let p = &self.layout().nodes[i];
            Semantic {
                id: n.id,
                parent: (n.parent != NONE).then(|| self.view.nodes[n.parent as usize].id),
                kind: n.kind,
                role: n.role,
                text: semantic_label(n.kind, self.text_of(i)),
                value: (n.value <= 10000 && n.kind != Kind::TextArea).then_some(n.value),
                series: &self.view.points
                    [n.series_start as usize..(n.series_start + n.series_len) as usize],
                state: n.state
                    | if p.hidden { state::HIDDEN } else { 0 }
                    | if p.disabled { state::DISABLED } else { 0 },
                action: n.action,
                bounds: p.bounds,
                visible_bounds: p.clip,
                clipped: p.bounds != p.clip,
            }
        })
    }
    /// The document first, then each open popup above it with its shadow.
    /// Scrollbars belong to their layer, so a menu covers the tracks below.
    pub fn paint(&self, painter: &mut impl Painter) {
        self.paint_layer(painter, None);
        for i in 0..self.layout().len {
            let p = &self.layout().nodes[i];
            if self.view.nodes[i].kind != Kind::Popup
                || p.hidden
                || p.clip.width == 0
                || p.clip.height == 0
            {
                continue;
            }
            self.popup_shadow(painter, i);
            self.paint_layer(painter, Some(i));
        }
        // Help never participates in hit testing or clips to a scroll parent.
        for i in 0..self.layout().len {
            let n = self.view.nodes[i];
            let p = self.layout().nodes[i];
            if n.kind != Kind::Tooltip
                || n.state & state::SELECTED == 0
                || p.hidden
                || p.disabled
                || p.clip.width == 0
                || p.clip.height == 0
                || self
                    .layout()
                    .modal_popup(self.view)
                    .is_some_and(|m| Layout::popup_of(self.view, i) != Some(m))
            {
                continue;
            }
            let clip = self.layout().viewport;
            let text = self.text_of(i);
            let bounds = crate::tooltip::bounds(p.clip, clip, text);
            if !painter.visible(bounds) {
                continue;
            }
            let background = self.color(theme::CARD, 0) & 0x00ff_ffff;
            let color = self.color(theme::TEXT, 0) & 0x00ff_ffff;
            painter.fill_rounded(bounds, 8, background, 255, clip);
            painter.stroke_rounded(
                bounds,
                8,
                [1; 4],
                self.color(theme::LINE, 0) & 0x00ff_ffff,
                255,
                clip,
            );
            let inner = bounds.inset([crate::tooltip::PAD; 4]);
            for (line, text) in crate::tooltip::lines(text, inner.width).enumerate() {
                let at = Rect {
                    y: inner.y + line as i32 * crate::tooltip::LINE_HEIGHT as i32,
                    height: crate::tooltip::LINE_HEIGHT,
                    ..inner
                };
                painter.text(at, text, crate::tooltip::FONT, color, inner.intersect(clip));
            }
        }
    }
    /// A soft drop shadow under a popup, inside the viewport.
    fn popup_shadow(&self, painter: &mut impl Painter, i: usize) {
        let p = &self.layout().nodes[i];
        let s = self.layout().style(self.view, i);
        let radius = u32::from(self.view.decoration(s).radius);
        let clip = self.layout().viewport;
        if !painter.visible(Rect {
            // Union of every grow/offset below: bottom reaches +6+4.
            // A row-band painter must not cull the last two shadow rows.
            x: p.bounds.x - 6,
            y: p.bounds.y - 2,
            width: p.bounds.width + 12,
            height: p.bounds.height + 12,
        }) {
            return;
        }
        for (grow, offset, alpha) in [(6u32, 4i32, 10u8), (4, 3, 14), (2, 2, 20), (1, 1, 26)] {
            let shadow = Rect {
                x: p.bounds.x - grow as i32,
                y: p.bounds.y - grow as i32 + offset,
                width: p.bounds.width + 2 * grow,
                height: p.bounds.height + 2 * grow,
            };
            painter.fill_rounded(shadow, radius + grow, 0, alpha, clip);
        }
    }
    fn paint_layer(&self, painter: &mut impl Painter, layer: Option<usize>) {
        for i in 0..self.layout().len {
            let n = &self.view.nodes[i];
            let p = &self.layout().nodes[i];
            if p.hidden
                || p.clip.width == 0
                || p.clip.height == 0
                || Layout::popup_of(self.view, i) != layer
                || !painter.visible(p.bounds.intersect(p.clip))
            {
                continue;
            }
            let mut s = self.layout().style(self.view, i);
            let mut decoration = self.view.decoration(s);
            s.color = self.color(s.color_token, s.color) & 0x00ff_ffff;
            s.background = self.color(s.background_token, s.background);
            decoration.border_color = self.color(decoration.border_token, decoration.border_color);
            if s.fill {
                fill_box(
                    painter,
                    p.bounds,
                    decoration.radius,
                    s.background & 0x00ff_ffff,
                    (s.background >> 24) as u8,
                    p.clip,
                );
            }
            if let Some(index) = decoration.background_image.checked_sub(HOST_IMAGE) {
                let picture = self
                    .images
                    .get(usize::from(index))
                    .and_then(|set| set.fit(p.bounds.width, p.bounds.height));
                if let Some(image) = picture {
                    let (w, h) = (u32::from(image.width), u32::from(image.height));
                    let at = Rect {
                        x: p.bounds.x + ((p.bounds.width - w) / 2) as i32,
                        y: p.bounds.y + ((p.bounds.height - h) / 2) as i32,
                        width: w,
                        height: h,
                    };
                    painter.image(at, image, p.clip);
                }
            } else if let Some(background) = usize::from(decoration.background_image)
                .checked_sub(1)
                .and_then(|preset| appearance::BACKGROUNDS.get(preset))
            {
                fill_gradient(painter, p.bounds, decoration.radius, background, p.clip);
            }
            if decoration.border_width != 0 {
                let (color, alpha) = if decoration.border_current_color {
                    (s.color, 255)
                } else {
                    (
                        decoration.border_color & 0x00ff_ffff,
                        (decoration.border_color >> 24) as u8,
                    )
                };
                painter.stroke_rounded(
                    p.bounds,
                    decoration.radius.into(),
                    decoration.border_widths(),
                    color,
                    alpha,
                    p.clip,
                );
            }
            let ring = n.state & state::FOCUSED != 0 && !decoration.outline_none;
            if ring && decoration.radius != 0 {
                painter.stroke_rounded(
                    p.bounds,
                    decoration.radius.into(),
                    [1; 4],
                    s.color,
                    255,
                    p.clip,
                );
            } else if ring {
                let r = p.bounds;
                for edge in [
                    Rect { height: 1, ..r },
                    Rect {
                        y: r.bottom() - 1,
                        height: 1,
                        ..r
                    },
                    Rect { width: 1, ..r },
                    Rect {
                        x: r.right() - 1,
                        width: 1,
                        ..r
                    },
                ] {
                    painter.fill(edge, s.color, p.clip);
                }
            }
            let r = p.bounds.inset(self.view.insets(s));
            let color = s.color;
            match n.kind {
                Kind::Tooltip => {
                    painter.text(
                        aligned(r, "?", s, decoration),
                        "?",
                        s.font_size,
                        color,
                        p.clip,
                    );
                }
                Kind::Text | Kind::Button | Kind::Cell | Kind::TextInput => {
                    let text = self.text_of(i);
                    let at = aligned(r, text, s, decoration);
                    painter.text(at, text, s.font_size, color, p.clip);
                    if decoration.semibold() {
                        painter.text(Rect { x: at.x + 1, ..at }, text, s.font_size, color, p.clip);
                    }
                }
                Kind::TextArea => self.text_area(painter, i, r, s, p.clip),
                Kind::Separator => painter.fill(Rect { height: 1, ..r }, color, p.clip),
                Kind::Icon => {
                    let set = self.image_named(self.text_of(i));
                    let image = set.and_then(|set| set.fit(r.width, r.height));
                    if let (Some(set), Some(image)) = (set, image) {
                        // Centred in the content box, at its built size; a
                        // `tint-` set is a mask drawn in the element's colour.
                        let (w, h) = (u32::from(image.width), u32::from(image.height));
                        let at = Rect {
                            x: r.x + ((r.width - w) / 2) as i32,
                            y: r.y + ((r.height - h) / 2) as i32,
                            width: w,
                            height: h,
                        };
                        if set.name.starts_with(crate::image::TINT_PREFIX) {
                            painter.tinted_image(at, image, color, 255, p.clip);
                        } else if set.name.starts_with(crate::image::PICTURE_PREFIX) {
                            painter.picture(at, image, p.clip);
                        } else {
                            painter.image(at, image, p.clip);
                        }
                    } else if let Some(mask) = self
                        .text_of(i)
                        .strip_prefix("mask8:")
                        .filter(|hex| hex.len() == 16)
                        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
                    {
                        // Bounded, pointer-free thumbnails from package metadata.
                        // Exactly 64 cells; no image decoder or resource lookup.
                        let cell = r.width.min(r.height) / 8;
                        let left = r.x + ((r.width - cell * 8) / 2) as i32;
                        let top = r.y + ((r.height - cell * 8) / 2) as i32;
                        for bit in 0..64 {
                            if mask & (1u64 << bit) != 0 && cell != 0 {
                                painter.fill(
                                    Rect {
                                        x: left + (bit % 8 * cell) as i32,
                                        y: top + (bit / 8 * cell) as i32,
                                        width: cell,
                                        height: cell,
                                    },
                                    color,
                                    p.clip,
                                );
                            }
                        }
                    } else if !paint_package_icon(painter, self.text_of(i), r, p.clip) {
                        fill_box(
                            painter,
                            Rect {
                                width: r.width.min(12),
                                height: r.height.min(12),
                                ..r
                            },
                            decoration.radius,
                            color,
                            255,
                            p.clip,
                        )
                    }
                }
                Kind::ValueBar => {
                    // A styled background is the track; otherwise the built-in one.
                    if !s.fill {
                        fill_box(
                            painter,
                            r,
                            decoration.radius,
                            self.theme.color(theme::GRID, 0) & 0x00ff_ffff,
                            255,
                            p.clip,
                        );
                    }
                    if n.value <= 10000 {
                        fill_box(
                            painter,
                            Rect {
                                width: r.width * n.value as u32 / 10000,
                                ..r
                            },
                            decoration.radius,
                            color,
                            255,
                            p.clip,
                        );
                    } else {
                        painter.text(r, "--", s.font_size, color, p.clip);
                    }
                }
                Kind::Slider => {
                    let Some(g) = crate::slider::geometry(r) else {
                        continue;
                    };
                    // The track, the part up to the thumb in the element's
                    // colour, then a light round thumb (muted while disabled).
                    let radius = (g.track.height / 2) as u8;
                    let track = self.theme.color(theme::TRACK, 0);
                    fill_box(
                        painter,
                        g.track,
                        radius,
                        track & 0x00ff_ffff,
                        (track >> 24) as u8,
                        p.clip,
                    );
                    if n.value <= 10000 {
                        let filled = Rect {
                            width: (g.centre(n.value) - g.track.x) as u32,
                            ..g.track
                        };
                        fill_box(painter, filled, radius, color, 255, p.clip);
                        let thumb = g.thumb(n.value);
                        let shadow = Rect {
                            x: thumb.x - 1,
                            width: thumb.width + 2,
                            height: thumb.height + 2,
                            ..thumb
                        };
                        painter.fill_rounded(shadow, g.knob / 2 + 1, 0, 80, p.clip);
                        let face = if p.disabled {
                            color
                        } else {
                            self.color(theme::TEXT, 0) & 0x00ff_ffff
                        };
                        painter.fill_rounded(thumb, g.knob / 2, face, 255, p.clip);
                    }
                }
                Kind::Switch => {
                    let Some(g) = crate::switch::geometry(r) else {
                        continue;
                    };
                    // On: the element's colour (the theme accent unless CSS
                    // says otherwise), its track a translucent tint of it.
                    // Off: a grey knob on the plain track.
                    let on = n.state & state::SELECTED != 0;
                    let dim = |alpha: u32| -> u8 {
                        (if p.disabled { alpha * 45 / 100 } else { alpha }) as u8
                    };
                    let (track, track_alpha) = if on {
                        (color, 112)
                    } else {
                        let t = self.theme.color(theme::TRACK, 0);
                        (t & 0x00ff_ffff, t >> 24)
                    };
                    let radius = g.track.height / 2;
                    painter.fill_rounded(g.track, radius, track, dim(track_alpha), p.clip);
                    let knob = g.knob(on);
                    let shadow = Rect {
                        y: knob.y + 1,
                        ..knob
                    };
                    painter.fill_rounded(shadow, knob.width / 2, 0, dim(70), p.clip);
                    let face = if on {
                        color
                    } else {
                        self.color(theme::MUTED, 0) & 0x00ff_ffff
                    };
                    painter.fill_rounded(knob, knob.width / 2, face, dim(255), p.clip);
                    if n.state & state::FOCUSED != 0 && !p.disabled {
                        let ring = Rect {
                            x: r.x - 2,
                            y: r.y - 2,
                            width: r.width + 4,
                            height: r.height + 4,
                        };
                        let accent = self.color(theme::ACCENT, 0) & 0x00ff_ffff;
                        painter.stroke_rounded(ring, ring.height / 2, [2; 4], accent, 160, p.clip);
                    }
                }
                Kind::Ring => {
                    // The track in the theme's track colour, then the arc in
                    // the element's colour; children paint over the hole.
                    let track = self.theme.color(theme::TRACK, 0);
                    let dim = if p.disabled { 115 } else { 255 };
                    crate::ring::paint(
                        painter,
                        r,
                        n.value,
                        (track & 0x00ff_ffff, (track >> 24) as u8),
                        color,
                        dim,
                        p.clip,
                    );
                }
                Kind::Chart => self.chart(painter, n, r, color, decoration.fill_opacity, p.clip),
                _ => {}
            }
        }
        // Tracks overlay descendants; painting them during parent traversal
        // allowed a child surface to hide the only pointer scroll control.
        for i in 0..self.layout().len {
            if Layout::popup_of(self.view, i) != layer {
                continue;
            }
            if let Some(bar) = self.scrollbar(i) {
                let clip = self.layout().nodes[i].clip;
                if painter.visible(bar.handle().intersect(clip)) {
                    self.handle(painter, bar.handle(), clip);
                }
            }
        }
    }
    /// The handle of a scroll bar, rounded along its thin side.
    fn handle(&self, painter: &mut impl Painter, r: Rect, clip: Rect) {
        let color = self.theme.handle();
        let radius = (r.width.min(r.height) / 2) as u8;
        fill_box(
            painter,
            r,
            radius,
            color & 0x00ff_ffff,
            (color >> 24) as u8,
            clip,
        );
    }
    /// The shown lines of a `ui-text-area`: the selection behind them, the
    /// caret while focused, and the position strip when the text is longer.
    fn text_area(&self, painter: &mut impl Painter, i: usize, r: Rect, s: Style, clip: Rect) {
        use crate::text_area as area;
        let n = &self.view.nodes[i];
        let text = self.text_of(i);
        let g = area::geometry_with_scroll(r, n.value, n.scroll_x);
        let size = s.font_size;
        let line = area::line_height(size);
        let clip = clip.intersect(g.text);
        let focused = n.state & state::FOCUSED != 0;
        let caret = (focused && area::caret_shown(n.scroll_y)).then(|| area::caret(n.scroll_y));
        let selection = area::selection(n.scroll_y);
        let selected = self.color(theme::SELECTED, 0);
        let unfocused = self.color(theme::TRACK, 0);
        let (shade, alpha) = if focused {
            (selected & 0x00ff_ffff, (selected >> 24) as u8)
        } else {
            (unfocused & 0x00ff_ffff, (unfocused >> 24) as u8)
        };
        let lead = (line - u32::from(size)) as i32 / 2;
        let mut start = 0;
        for (row, text_line) in text.split('\n').enumerate() {
            let top = g.text.y + (row as u32 * line) as i32;
            if top >= clip.bottom() {
                break;
            }
            let end = start + text_line.len();
            // `text-align: right` sets each line against the right edge (a
            // column of line numbers); the area itself is never edited so.
            let shift = if s.text_align == 2 {
                g.text.width.saturating_sub(area::width(text_line, size)) as i32
            } else {
                0
            };
            let row_box = Rect {
                y: top,
                height: line,
                x: g.text.x + shift,
                ..g.text
            };
            if top + line as i32 > clip.y {
                if selection.start < selection.end
                    && selection.start <= end
                    && selection.end > start
                {
                    let from = selection.start.max(start) - start;
                    let to = selection.end.min(end) - start;
                    let x0 = area::x_of(text_line, from, size);
                    // A selected line break shows as a narrow block after the line.
                    let x1 = area::x_of(text_line, to, size)
                        + if selection.end > end {
                            (size / 3) as i32
                        } else {
                            0
                        };
                    painter.fill_alpha(
                        Rect {
                            x: row_box.x + x0,
                            width: (x1 - x0).max(0) as u32,
                            ..row_box
                        },
                        shade,
                        alpha,
                        clip,
                    );
                }
                for (x, run) in area::runs(text_line, size) {
                    let at = Rect {
                        x: row_box.x + x,
                        y: top + lead,
                        width: g.text.width.saturating_sub(x.max(0) as u32),
                        height: u32::from(size),
                    };
                    if at.x >= clip.right() {
                        break;
                    }
                    painter.text(at, run, size, s.color, clip);
                }
                if let Some(c) = caret.filter(|c| (start..=end).contains(c)) {
                    let x = area::x_of(text_line, c - start, size);
                    painter.fill(
                        Rect {
                            x: row_box.x + x,
                            width: 2,
                            ..row_box
                        },
                        s.color,
                        clip,
                    );
                }
            }
            start = end + 1;
        }
        // Its strips take the pointer; the handles in their middle are seen.
        let outer = self.layout().nodes[i].clip;
        if let Some(thumb) = g.thumb(n.value) {
            let side = (thumb.width - HANDLE_WIDTH) / 2;
            let seen = Rect {
                x: thumb.x + side as i32,
                width: HANDLE_WIDTH,
                ..thumb
            };
            self.handle(painter, seen, outer);
        }
        if let Some(thumb) = g.horizontal_thumb(n.scroll_x) {
            let side = (thumb.height - HANDLE_WIDTH) / 2;
            let seen = Rect {
                y: thumb.y + side as i32,
                height: HANDLE_WIDTH,
                ..thumb
            };
            self.handle(painter, seen, outer);
        }
    }
    pub fn scrollbar(&self, index: usize) -> Option<Scrollbar> {
        let p = self.layout().nodes.get(index)?;
        let s = self.layout().style(self.view, index);
        let content = p.bounds.inset(self.view.insets(s));
        let height = content.height;
        let width = content.width;
        if s.overflow != 2
            || p.hidden
            || p.disabled
            || height == 0
            || width < 8
            || p.content_height <= height
        {
            return None;
        }
        let track = Rect {
            x: content.right() - 8,
            y: content.y,
            width: 8,
            height,
        };
        Scrollbar::new(track, p.content_height, p.scroll_y)
    }
    fn chart(
        &self,
        painter: &mut impl Painter,
        node: &Node,
        r: Rect,
        color: u32,
        fill_opacity: u8,
        clip: Rect,
    ) {
        if r.width < 48 || r.height < 32 {
            return;
        }
        let graph = Rect {
            x: r.x + 36,
            y: r.y + 6,
            width: r.width - 36,
            height: r.height - 22,
        };
        let clip = clip.intersect(r);
        // Labels are 12 px tall. A graph too short for all five to stand
        // apart keeps every other one (100%, 50%, 0%), or only the ends;
        // every grid line is still drawn.
        let spacing = (graph.height - 1) / 4;
        let every = if spacing >= 12 {
            1
        } else if spacing * 2 >= 12 {
            2
        } else {
            4
        };
        for (tick, label) in ["100%", "75%", "50%", "25%", "0%"].iter().enumerate() {
            let y = graph.y + (tick as u32 * (graph.height - 1) / 4) as i32;
            painter.line(
                (graph.x, y),
                (graph.right() - 1, y),
                self.theme.color(theme::GRID, 0) & 0x00ff_ffff,
                clip,
            );
            if tick % every != 0 {
                continue;
            }
            painter.text(
                Rect {
                    x: r.x,
                    y: y - 6,
                    width: 35,
                    height: 12,
                },
                label,
                12,
                self.theme.color(theme::MUTED, 0) & 0x00ff_ffff,
                clip,
            );
        }
        let points = &self.view.points
            [node.series_start as usize..(node.series_start + node.series_len) as usize];
        let Some(first) = points.first() else {
            return;
        };
        let last = points.last().unwrap();
        let duration = last.time_ms.saturating_sub(first.time_ms);
        time_axis(painter, graph, duration, clip, self.theme);
        let plot_clip = clip.intersect(graph);
        let position = |point: &Point| {
            (point.value <= 10000).then(|| {
                let x = if duration == 0 {
                    graph.right() - 1
                } else {
                    graph.x
                        + ((point.time_ms - first.time_ms) as u128 * (graph.width - 1) as u128
                            / duration as u128) as i32
                };
                let y =
                    graph.bottom() - 1 - ((graph.height - 1) * point.value as u32 / 10000) as i32;
                (x, y)
            })
        };
        if fill_opacity != 0 {
            let mut positions = [None; 60];
            for (slot, point) in positions.iter_mut().zip(points) {
                *slot = position(point);
            }
            area(
                painter,
                &positions[..points.len()],
                graph.bottom(),
                color,
                fill_opacity,
                plot_clip,
            );
        }
        let mut previous = None;
        for point in points {
            let Some((x, y)) = position(point) else {
                previous = None;
                continue;
            };
            if let Some(from) = previous {
                painter.line(from, (x, y), color, plot_clip);
            }
            painter.fill(
                Rect {
                    x: x - 1,
                    y: y - 1,
                    width: 3,
                    height: 3,
                },
                color,
                plot_clip,
            );
            previous = Some((x, y));
        }
    }
}

/// A semantic label: an area's shown lines are cut to one leaf's bound on a
/// character boundary, so publications keep their per-element limit.
pub(crate) fn semantic_label(kind: Kind, text: &str) -> &str {
    if kind != Kind::TextArea || text.len() <= MAX_LEAF_TEXT {
        return text;
    }
    let mut end = MAX_LEAF_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// One line of text in the content box: CSS text-align across it and
/// vertical-align within its height. Text wider than the box keeps its start;
/// a line box taller than the content box overflows both edges when centred,
/// as in CSS, and the node clip bounds what is drawn.
fn aligned(r: Rect, text: &str, s: Style, decoration: Decoration) -> Rect {
    let size = u32::from(s.font_size);
    // Left alignment does not use the advance. Avoid a second glyph walk for
    // each visible text node in every raster band.
    let width = if s.text_align == 0 {
        0
    } else {
        crate::font::ui_font_text_width(text, s.font_size)
    };
    let x = match s.text_align {
        1 => r.width.saturating_sub(width) / 2,
        2 => r.width.saturating_sub(width),
        _ => 0,
    };
    let spare = r.height as i32 - size as i32;
    let y = match decoration.vertical_align & !Decoration::SEMIBOLD {
        1 => spare.div_euclid(2),
        2 => spare,
        _ => 0,
    };
    Rect {
        x: r.x + x as i32,
        y: r.y + y,
        width: r.width - x,
        height: (r.height as i32 - y).max(0) as u32,
    }
}

/// The area under each run of consecutive available samples, down to the
/// plot baseline. An unavailable sample breaks the area as it breaks the line.
/// Rows below every vertex share one set of spans, painted as one rectangle each.
fn area<P: Painter>(
    painter: &mut P,
    positions: &[Option<(i32, i32)>],
    bottom: i32,
    color: u32,
    alpha: u8,
    clip: Rect,
) {
    let segments = || {
        positions
            .windows(2)
            .filter_map(|pair| Some((pair[0]?, pair[1]?)))
    };
    let Some(top) = segments().map(|(a, b)| a.1.min(b.1)).min() else {
        return;
    };
    let deepest = segments().map(|(a, b)| a.1.max(b.1)).max().unwrap_or(top);
    let (first, last) = (top.max(clip.y), bottom.min(clip.bottom()));
    let rows = |painter: &mut P, y: i32, height: i32| {
        let band = Rect {
            x: clip.x,
            y,
            width: clip.width,
            height: height as u32,
        };
        if !painter.visible(band) {
            return;
        }
        let mut emit = |run: Option<(i32, i32)>| {
            if let Some((start, end)) = run {
                let span = Rect {
                    x: start,
                    width: (end - start + 1) as u32,
                    ..band
                };
                painter.fill_alpha(span, color, alpha, clip);
            }
        };
        let mut run: Option<(i32, i32)> = None;
        for ((xa, ya), (xb, yb)) in segments() {
            let Some((start, end)) = covered((xa, ya), (xb, yb), y) else {
                continue;
            };
            run = match run {
                Some((pending, stop)) if start <= stop + 1 => Some((pending, stop.max(end))),
                pending => {
                    emit(pending);
                    Some((start, end))
                }
            };
        }
        emit(run);
    };
    for y in first..deepest.min(last) {
        rows(painter, y, 1);
    }
    let uniform = deepest.max(first);
    if uniform < last {
        rows(painter, uniform, last - uniform);
    }
}

/// Columns of one segment whose line point lies at or above row `y`.
fn covered((xa, ya): (i32, i32), (xb, yb): (i32, i32), y: i32) -> Option<(i32, i32)> {
    if y >= ya.max(yb) {
        return Some((xa, xb));
    }
    if y < ya.min(yb) {
        return None;
    }
    // The row crosses the segment strictly between its endpoint rows.
    let (dx, dy) = (i64::from(xb - xa), i64::from(yb - ya));
    if dx == 0 {
        Some((xa, xa))
    } else if dy > 0 {
        Some((xa, xa + (i64::from(y - ya) * dx / dy) as i32))
    } else {
        let (numerator, denominator) = (i64::from(ya - y) * dx, -dy);
        Some((
            xa + ((numerator + denominator - 1) / denominator) as i32,
            xb,
        ))
    }
}

// ASCII labels use conservative 12px cells at 12px font size. Reserve whole
// labels before painting: adapters need not provide font metrics, and narrow
// charts omit intermediate/oldest labels rather than overlap or truncate them.
fn time_axis<P: Painter>(
    painter: &mut P,
    graph: Rect,
    duration: u64,
    clip: Rect,
    theme: theme::Theme,
) {
    let latest = SecondsAgo::new(0);
    if graph.width < latest.width() {
        return;
    }
    let right = graph.right() - latest.width() as i32;
    let tick = |painter: &mut P, x, label_x, label: &SecondsAgo| {
        painter.line(
            (x, graph.y),
            (x, graph.bottom() - 1),
            theme.color(theme::GRID, 0) & 0x00ff_ffff,
            clip,
        );
        let bounds = Rect {
            x: label_x,
            y: graph.bottom() + 4,
            width: label.width(),
            height: 12,
        };
        painter.text(
            bounds,
            label.text(),
            12,
            theme.color(theme::MUTED, 0) & 0x00ff_ffff,
            clip.intersect(bounds),
        );
    };
    tick(painter, graph.right() - 1, right, &latest);
    if duration == 0 {
        return;
    }
    let oldest = SecondsAgo::new(duration);
    let left_end = graph.x + oldest.width() as i32;
    if left_end + 8 > right {
        return;
    }
    tick(painter, graph.x, graph.x, &oldest);
    let age = duration / 2;
    if age == 0 {
        return;
    }
    let middle = SecondsAgo::new(age);
    // Position the tick at the labelled millisecond, including odd durations.
    let x = graph.x
        + (u128::from(duration - age) * u128::from(graph.width - 1) / u128::from(duration)) as i32;
    let label_x = x - middle.width() as i32 / 2;
    if label_x >= left_end + 8 && label_x + middle.width() as i32 + 8 <= right {
        tick(painter, x, label_x, &middle);
    }
}

struct SecondsAgo {
    // Full u64 milliseconds: "-18446744073709551.615 s".
    bytes: [u8; 24],
    len: usize,
}
impl SecondsAgo {
    fn new(ms: u64) -> Self {
        let mut label = Self {
            bytes: [0; 24],
            len: 0,
        };
        if ms != 0 {
            label.push(b'-');
        }
        let mut seconds = ms / 1000;
        let mut digits = [0; 20];
        let mut count = 0;
        loop {
            digits[count] = b'0' + (seconds % 10) as u8;
            count += 1;
            seconds /= 10;
            if seconds == 0 {
                break;
            }
        }
        for digit in digits[..count].iter().rev() {
            label.push(*digit);
        }
        let fraction = ms % 1000;
        if fraction != 0 {
            label.push(b'.');
            label.push(b'0' + (fraction / 100) as u8);
            if fraction % 100 != 0 {
                label.push(b'0' + (fraction / 10 % 10) as u8);
                if fraction % 10 != 0 {
                    label.push(b'0' + (fraction % 10) as u8);
                }
            }
        }
        label.push(b' ');
        label.push(b's');
        label
    }
    fn push(&mut self, byte: u8) {
        self.bytes[self.len] = byte;
        self.len += 1;
    }
    fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
    fn width(&self) -> u32 {
        self.len as u32 * 12
    }
}

fn paint_package_icon(painter: &mut impl Painter, name: &str, bounds: Rect, clip: Rect) -> bool {
    let Some(key) = crate::package_icon::digest(name) else {
        return false;
    };
    let Some(side) = crate::package_icon::fit(bounds.width, bounds.height).map(u32::from) else {
        return false;
    };
    let at = Rect {
        x: bounds.x + ((bounds.width - side) / 2) as i32,
        y: bounds.y + ((bounds.height - side) / 2) as i32,
        width: side,
        height: side,
    };
    painter.package_icon(key, at, clip)
}
