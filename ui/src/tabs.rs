//! A strip of tabs over the band or page the chosen one belongs to.
//!
//! The markup, for tabs named `tab`:
//!
//! ```html
//! <nav class="tab-strip" id="tabs">
//!   <ui-list-item class="tab-item" id="tab-0" action="tab-0" bind:selected="tab-0-selected" bind:hidden="tab-0-hidden">
//!     <ui-icon class="tab-icon" id="tab-0-icon" src="tint-page"></ui-icon>
//!     <span class="tab-title" id="tab-0-name" bind:text="tab-0-title"></span>
//!     <button class="tab-close" id="tab-0-close" action="tab-0-close">×</button>
//!   </ui-list-item>
//!   <button class="tab-add" id="new-tab" action="new">+</button>
//! </nav>
//! <section class="tab-band" id="band"></section>
//! ```
//!
//! A tab closes when it holds a `.tab-close` button; without one, or with it
//! hidden, it stays. The icon and the button that adds a tab are optional too.
//! Tabs are 240 px wide and share the strip once they no longer fit. The
//! application keeps the tabs and which one is chosen, reads presses with
//! [`Tabs::press`] and answers the bindings with [`Tabs::flag`] and
//! [`Tabs::title`]. A title wider than its tab is cut at its edge. An
//! application that lays the bound view out itself can do better with
//! [`Tabs::make_room`] and [`Tabs::shorten`].
use crate::{layout::Layout, menu::symbol_of, state, text_size, Document};

/// One tab, by the names the markup above derives from `NAME-N`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab {
    /// Id and action of the tab: `NAME-N`.
    pub id: u32,
    /// `bind:text` of its title: `NAME-N-title`.
    pub title: u32,
    /// `bind:selected`: `NAME-N-selected`.
    pub selected: u32,
    /// `bind:hidden`: `NAME-N-hidden`.
    pub hidden: u32,
    /// Id and action of its closing button: `NAME-N-close`.
    pub close: u32,
}
/// What a press on the strip asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Select(usize),
    Close(usize),
}
/// The places for `N` tabs, at most ten.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tabs<const N: usize>(pub [Tab; N]);
impl<const N: usize> Tabs<N> {
    pub const fn named(name: &str) -> Self {
        const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        const { assert!(N <= DIGITS.len()) };
        let mut tabs = [Tab {
            id: 0,
            title: 0,
            selected: 0,
            hidden: 0,
            close: 0,
        }; N];
        let mut i = 0;
        while i < N {
            let n = DIGITS[i];
            tabs[i] = Tab {
                id: symbol_of(&[name, "-", n]),
                title: symbol_of(&[name, "-", n, "-title"]),
                selected: symbol_of(&[name, "-", n, "-selected"]),
                hidden: symbol_of(&[name, "-", n, "-hidden"]),
                close: symbol_of(&[name, "-", n, "-close"]),
            };
            i += 1;
        }
        Self(tabs)
    }
    /// The press `action` stands for, on one of the `count` tabs shown.
    pub fn press(&self, action: u32, count: usize) -> Option<Press> {
        self.0.iter().take(count).enumerate().find_map(|(i, tab)| {
            if action == tab.id {
                Some(Press::Select(i))
            } else if action == tab.close {
                Some(Press::Close(i))
            } else {
                None
            }
        })
    }
    /// The strip's bindings with `count` tabs, `active` the chosen one: each
    /// place without a tab is hidden. None for any other key.
    pub fn flag(&self, key: u32, active: usize, count: usize) -> Option<bool> {
        self.0.iter().enumerate().find_map(|(i, tab)| {
            if key == tab.selected {
                Some(i == active)
            } else if key == tab.hidden {
                Some(i >= count)
            } else {
                None
            }
        })
    }
    /// The tab whose title `key` asks for.
    pub fn title(&self, key: u32) -> Option<usize> {
        self.0.iter().position(|tab| tab.title == key)
    }
    /// In tabs narrower than [`CLOSE_WIDTH`] only the chosen one keeps its
    /// closing mark: the others give that room to their titles. True when the
    /// view has to be laid out again.
    pub fn make_room(&self, view: &mut Document, layout: &Layout) -> bool {
        let mut changed = false;
        for tab in &self.0 {
            let at = |id| (0..usize::from(view.len)).find(|i| view.nodes[*i].id == id);
            let (Some(item), Some(close)) = (at(tab.id), at(tab.close)) else {
                continue;
            };
            let narrow = !layout.nodes[item].hidden
                && layout.nodes[item].bounds.width < text_size::length(CLOSE_WIDTH);
            if narrow
                && view.nodes[item].state & state::SELECTED == 0
                && view.nodes[close].state & state::HIDDEN == 0
            {
                view.nodes[close].state |= state::HIDDEN;
                changed = true;
            }
        }
        changed
    }
    /// End each title wider than its place with an ellipsis, by a layout of
    /// this same bound view. Its widths do not depend on the titles, so the
    /// layout stays right.
    pub fn shorten(&self, view: &mut Document, layout: &Layout) {
        for i in 0..usize::from(view.len) {
            if layout.nodes[i].hidden || self.title(view.nodes[i].bindings[0]).is_none() {
                continue;
            }
            layout.shorten(view, i);
        }
    }
}
/// The narrowest tab, in pixels beside standard text, that shows its closing mark unless chosen.
pub const CLOSE_WIDTH: u32 = 120;
/// The tab chosen once tab `closed` is gone and `left` remain: the same one,
/// or, when that was the one closed, its neighbour.
pub const fn after_closing(active: usize, closed: usize, left: usize) -> usize {
    if active > closed || active >= left {
        active.saturating_sub(1)
    } else {
        active
    }
}
