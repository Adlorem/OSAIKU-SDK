//! Bounded formatted text bindings for application views and trusted dialogs.
use core::fmt::{self, Write};
pub struct Text {
    bytes: [u8; 256],
    len: usize,
}
impl Text {
    pub const EMPTY: Self = Self {
        bytes: [0; 256],
        len: 0,
    };
    pub fn clear(&mut self) {
        self.len = 0;
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}
impl Write for Text {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.len + s.len() > self.bytes.len() {
            return Err(fmt::Error);
        }
        self.bytes[self.len..self.len + s.len()].copy_from_slice(s.as_bytes());
        self.len += s.len();
        Ok(())
    }
}
/// Write `text` as it is, or its beginning with an ellipsis, so that it is no
/// wider than `width` pixels at font size `size`. For a text whose place is
/// known before the layout; `Layout::shorten` does the same after it.
pub fn fitting(out: &mut impl Write, text: &str, size: u16, width: u32) -> fmt::Result {
    use crate::font::{ui_font_text_end, ui_font_text_width};
    if ui_font_text_end(text, size, width) == text.len() {
        return out.write_str(text);
    }
    // Side by side the two may be a pixel wider than one by one.
    let room = width.saturating_sub(ui_font_text_width("…", size) + 1);
    out.write_str(text[..ui_font_text_end(text, size, room)].trim_end())?;
    out.write_str("…")
}
pub trait Model {
    fn text(&self, key: u32, out: &mut Text) -> fmt::Result;
    fn flag(&self, key: u32) -> Option<bool>;
    /// `bind:value` of a `ui-value-bar`: 0..=10000 basis points, `Some(None)`
    /// when unavailable, or `crate::busy`. Models without values refuse such
    /// bindings.
    fn value(&self, _key: u32) -> Option<Option<u16>> {
        None
    }
}
/// The node value a model binds, or None to refuse the binding.
fn bound_value(model: &impl Model, key: u32) -> Option<u16> {
    match model.value(key)? {
        Some(v) if v <= 10000 || crate::busy_turn(v).is_some() => Some(v),
        Some(_) => None,
        None => Some(10001),
    }
}

/// Verify a text-only recipe against an authoritative template and model.
/// Focus and scrolling may vary; labels, actions, layout, visibility and enabled
/// state cannot be rewritten by an untrusted transport. No allocation is used.
pub fn matches(template: &crate::Document, document: &crate::Document, model: &impl Model) -> bool {
    matches_scrolled(template, document, model, (0, 0))
}

/// As [`matches`], for a document whose host asked for `scroll`: the node with
/// that id stands at exactly that offset, whether or not its own style makes
/// it scroll. An id of 0 names no node.
pub fn matches_scrolled(
    template: &crate::Document,
    document: &crate::Document,
    model: &impl Model,
    scroll: (u32, u32),
) -> bool {
    if template.validate().is_err()
        || document.validate().is_err()
        || template.len != document.len
        || template.point_len != 0
        || document.point_len != 0
        || !crate::text_size::same_looks(template, document)
        || !crate::text_size::same_lists(template, document)
    {
        return false;
    }
    let mut text = Text::EMPTY;
    for i in 0..template.len as usize {
        let mut expected = crate::text_size::sized(template.nodes[i]);
        let actual = document.nodes[i];
        // The rows of a list have values, their prototype has none.
        if crate::virtual_list::in_template(template, i) {
            expected.text_start = actual.text_start;
            if template.text_of(i) != document.text_of(i) || expected != actual {
                return false;
            }
            continue;
        }
        if expected.bindings[2] != 0 {
            return false;
        }
        if expected.bindings[1] != 0 {
            let Some(value) = bound_value(model, expected.bindings[1]) else {
                return false;
            };
            expected.value = value;
        }
        text.clear();
        let label = if expected.bindings[0] == 0 {
            template.text_of(i)
        } else {
            if model.text(expected.bindings[0], &mut text).is_err() {
                return false;
            }
            text.as_str()
        };
        if label != document.text_of(i) {
            return false;
        }
        expected.text_start = actual.text_start;
        expected.text_len = actual.text_len;
        for (slot, flag) in [
            (3, crate::state::HIDDEN),
            (4, crate::state::DISABLED),
            (5, crate::state::SELECTED),
        ] {
            if expected.bindings[slot] != 0 {
                let Some(value) = model.flag(expected.bindings[slot]) else {
                    return false;
                };
                expected.state = (expected.state & !flag) | if value { flag } else { 0 };
            }
        }
        expected.state |= actual.state & (crate::state::FOCUSED | crate::state::FOCUS_RING);
        if scroll.0 != 0 && expected.id == scroll.0 {
            expected.scroll_y = scroll.1;
        } else if expected.style.overflow == 2 || expected.narrow.overflow == 2 {
            expected.scroll_y = actual.scroll_y;
        }
        if expected != actual {
            return false;
        }
    }
    true
}

/// Bind text and boolean state without a Document-sized stack temporary.
pub fn bind_into(
    template: &crate::Document,
    model: &impl Model,
    out: &mut crate::Document,
) -> Result<(), crate::Error> {
    template.validate()?;
    if template.point_len != 0 {
        return Err(crate::Error::Binding);
    }
    out.nodes.copy_from_slice(&template.nodes);
    out.state_styles.copy_from_slice(&template.state_styles);
    out.state_style_len = template.state_style_len;
    out.decorations.copy_from_slice(&template.decorations);
    out.decoration_len = template.decoration_len;
    out.lists.copy_from_slice(&template.lists);
    out.list_len = template.list_len;
    out.len = template.len;
    out.point_len = 0;
    out.points.fill(crate::Point::EMPTY);
    bind_copied(model, out, &template.text[..template.text_len as usize])
}

/// Bind an already decoded template, using only a bounded text scratch buffer.
/// This lets services retain compact wire templates instead of full Documents.
/// On failure discard the partial document, as with `bind_into`.
pub fn bind_in_place(model: &impl Model, out: &mut crate::Document) -> Result<(), crate::Error> {
    out.validate()?;
    if out.point_len != 0 {
        return Err(crate::Error::Binding);
    }
    let source = out.text;
    let len = out.text_len as usize;
    bind_copied(model, out, &source[..len])
}

fn bind_copied(
    model: &impl Model,
    out: &mut crate::Document,
    source: &[u8],
) -> Result<(), crate::Error> {
    out.text_len = 0;
    out.text.fill(0);
    let mut text = Text::EMPTY;
    for i in 0..out.len as usize {
        // The rows of a list have values, their prototype has none.
        let prototype = crate::virtual_list::in_template(out, i);
        let node = &mut out.nodes[i];
        if node.bindings[2] != 0 {
            return Err(crate::Error::Binding);
        }
        if node.bindings[1] != 0 && !prototype {
            node.value = bound_value(model, node.bindings[1]).ok_or(crate::Error::Binding)?;
        }
        text.clear();
        let label = if node.bindings[0] == 0 || prototype {
            let start = node.text_start as usize;
            core::str::from_utf8(
                source
                    .get(start..start + node.text_len as usize)
                    .ok_or(crate::Error::Binding)?,
            )
            .map_err(|_| crate::Error::Binding)?
        } else {
            model
                .text(node.bindings[0], &mut text)
                .map_err(|_| crate::Error::Binding)?;
            text.as_str()
        };
        let start = out.text_len as usize;
        if start + label.len() > out.text.len() {
            return Err(crate::Error::Limit);
        }
        out.text[start..start + label.len()].copy_from_slice(label.as_bytes());
        node.text_start = out.text_len;
        node.text_len = label.len() as u16;
        out.text_len += node.text_len;
        for (slot, flag) in [
            (3, crate::state::HIDDEN),
            (4, crate::state::DISABLED),
            (5, crate::state::SELECTED),
        ] {
            if node.bindings[slot] != 0 && !prototype {
                let value = model
                    .flag(node.bindings[slot])
                    .ok_or(crate::Error::Binding)?;
                node.state = (node.state & !flag) | if value { flag } else { 0 };
            }
        }
    }
    crate::text_size::apply(out);
    out.validate()
}
