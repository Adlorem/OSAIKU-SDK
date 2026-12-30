//! Menus as deep as the application needs: those of a menu bar, and lists that a
//! button opens.
//!
//! The application describes its menus as a [`Tree`]. It keeps one [`State`],
//! hands it every event and lets it add the open menus to each view. A menu's
//! entries are not in the markup. It has the titles, and one hidden pattern that
//! gives the menus their look:
//!
//! ```html
//! <nav class="menu-bar" id="menu-bar">
//!   <ui-menu-title class="menu-title" id="menu-file" action="menu-file" bind:selected="file-menu-open">Plik</ui-menu-title>
//! </nav>
//! <ui-popup-menu class="menu" id="menu" action="menu-close" hidden>
//!   <ui-menu-item class="menu-item" id="menu-item"></ui-menu-item>
//!   <ui-separator class="menu-line" id="menu-line"></ui-separator>
//! </ui-popup-menu>
//! ```
//!
//! Only open menus take elements of the view, so the size of the whole tree does
//! not matter, nor how many levels it has.
//!
//! One press on a title opens its menu, also while another one is open. An entry
//! with a menu of its own opens it beside itself after a press, with the right
//! arrow key, or when the pointer stays on it for [`REST_MS`]. Entries keep
//! their accelerators while the menus are closed: the keyboard's command reaches
//! them as `input::COMMAND`, which [`State::event`] reports like a press.
use crate::{
    font::ui_font_text_width,
    image::ImageSet,
    input,
    layout::{Layout, Rect},
    paint::Painter,
    state, symbol,
    text_area::edit,
    Document, Error, Kind, Node, Style, MAX_NODES, NO_STATE_STYLE,
};

mod drawings;
mod marks;

/// The icons for commands that many applications have. An entry names one of
/// them without the prefix: `Entry::icon("open")`. They reach the painter with
/// the application's own images, so that only a program with menus carries them.
pub mod icons {
    use crate::image::ImageSet;
    pub const PREFIX: &str = "tint-menu-";
    pub use super::drawings::ICONS;
    /// The images of an application followed by these icons, for its painter:
    ///
    /// `static IMAGES: [ImageSet; ICONS.len() + menu::icons::ICONS.len()] = menu::icons::after(&ICONS);`
    pub const fn after<const N: usize>(own: &[ImageSet]) -> [ImageSet; N] {
        assert!(N == own.len() + ICONS.len());
        let mut all = [ICONS[0]; N];
        let mut i = 0;
        while i < N {
            all[i] = if i < own.len() {
                own[i]
            } else {
                ICONS[i - own.len()]
            };
            i += 1;
        }
        all
    }
}
/// Places of the marks in their table, which is sorted by name.
const MARK_ABOVE: usize = 0;
const MARK_BELOW: usize = 1;
const MARK_CHECK: usize = 2;
const MARK_MORE: usize = 3;

/// How long the pointer stays on an entry before its menu opens, or before the
/// menu of another entry closes. On its way to an open menu the pointer crosses
/// the entries beside it, which must not close that menu.
pub const REST_MS: u64 = 400;
/// How many levels can be open at once. A window's elements and its width run
/// out long before.
pub const DEPTH: usize = 32;
/// Id of the pattern that open menus are made from.
pub const PATTERN: u32 = symbol("menu");
/// The menus' dismissal action. Escape closes the last level with it, and a
/// press outside every menu closes the first one, and so all of them.
pub const CLOSE: u32 = symbol("menu-close");
/// The action of an entry that opens a menu.
const MORE: u32 = symbol("menu-more");
/// How far one press, or one step of the wheel, moves a menu that is taller
/// than its window.
const STEP: usize = 3;
/// Pixels between a title and its menu, and those by which the next level
/// covers the edge of the one before.
const BELOW: i32 = 2;
const OVERLAP: i32 = 3;

/// The marks in the value of a `ui-menu-item`.
pub mod item {
    /// It opens a menu.
    pub const MORE: u16 = 1;
    /// What it stands for is on.
    pub const CHECKED: u16 = 2;
    /// Not an entry: there are more above, or below.
    pub const ABOVE: u16 = 4;
    pub const BELOW: u16 = 8;
    pub const ALL: u16 = MORE | CHECKED | ABOVE | BELOW;
}

const fn hash(mut hash: u32, bytes: &[u8]) -> u32 {
    let mut i = 0;
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u32).wrapping_mul(16777619);
        i += 1;
    }
    hash
}
/// FNV-1a over consecutive parts: `symbol` of their concatenation.
pub(crate) const fn symbol_of(parts: &[&str]) -> u32 {
    let mut result = 2166136261;
    let mut p = 0;
    while p < parts.len() {
        result = hash(result, parts[p].as_bytes());
        p += 1;
    }
    result
}

/// One title of the menu bar, by the names the markup above derives from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Menu {
    /// Id and action of the title: `menu-NAME`.
    pub title: u32,
    /// `bind:selected` of the title: `NAME-menu-open`.
    pub open: u32,
    /// The menu it opens, as [`Tree::entries`] knows it: `NAME-menu`.
    pub menu: u32,
}
impl Menu {
    pub const fn named(name: &str) -> Self {
        Self {
            title: symbol_of(&["menu-", name]),
            open: symbol_of(&[name, "-menu-open"]),
            menu: symbol_of(&[name, "-menu"]),
        }
    }
}

/// One entry of a menu.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub label: &'a str,
    /// The keys that do the same, only shown here. The entry gets them when its
    /// action is one the keyboard knows: `input::COMMANDS`, `open`, `save` or
    /// `save-as`.
    pub keys: &'a str,
    /// One of [`icons`] without its prefix, or an image of the application.
    pub icon: &'a str,
    pub action: u32,
    /// The menu it opens, zero for none.
    pub menu: u32,
    pub disabled: bool,
    pub checked: bool,
    /// The menu stays open after a press, as for a switch.
    pub stays: bool,
}
impl<'a> Entry<'a> {
    /// A line between two groups of entries.
    pub const LINE: Entry<'static> = Entry::new("", 0);
    pub const fn new(label: &'a str, action: u32) -> Self {
        Self {
            label,
            keys: "",
            icon: "",
            action,
            menu: 0,
            disabled: false,
            checked: false,
            stays: false,
        }
    }
    /// An entry that opens `menu`.
    pub const fn more(label: &'a str, menu: u32) -> Self {
        Self {
            menu,
            ..Self::new(label, MORE)
        }
    }
    pub const fn keys(self, keys: &'a str) -> Self {
        Self { keys, ..self }
    }
    pub const fn icon(self, icon: &'a str) -> Self {
        Self { icon, ..self }
    }
    pub const fn when(self, ready: bool) -> Self {
        Self {
            disabled: !ready,
            ..self
        }
    }
    /// A switch or one of several choices: marked while `on`, and the menu stays
    /// open so that the person sees the mark move.
    pub const fn on(self, on: bool) -> Self {
        Self {
            checked: on,
            stays: true,
            ..self
        }
    }
    fn is_line(&self) -> bool {
        self.label.is_empty() && self.action == 0 && self.menu == 0
    }
    /// Whether the keyboard and the pointer stop here.
    fn takes(&self) -> bool {
        !self.disabled && (self.action != 0 || self.menu != 0)
    }
}

/// The menus of a window. A menu is a number of the application's choice other
/// than zero.
pub trait Tree {
    /// The menu bar from the left, without the titles that are hidden now.
    fn bar(&self) -> &[Menu] {
        &[]
    }
    /// Hand over the entries of `menu` from the top, always in the same order
    /// for the same data. A menu that is not there has none.
    fn entries(&self, menu: u32, each: &mut dyn FnMut(Entry<'_>));
}

/// An entry that a person has chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// Its menu and its place in it, counted from the top with the lines. Zeros
    /// for an accelerator.
    pub menu: u32,
    pub index: usize,
    pub action: u32,
}
/// What an event meant for the menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing: the application handles the event itself.
    Ignored,
    /// It was theirs. True when the window has to be drawn again.
    Taken(bool),
    /// An entry was chosen by a press or an accelerator: do its action.
    Command(Choice),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Level {
    menu: u32,
    /// The entry of the level before that has opened this one.
    from: u16,
    /// The first entry to show of a menu taller than its window.
    first: u16,
}
/// Which menus are open. It has no copy of their entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    levels: [Level; DEPTH],
    open: u8,
    /// The element that the first level opened at.
    at: u32,
    /// The entry with the pointer or the keyboard on it: its level and place.
    here: Option<(u8, u16)>,
    /// The pointer has opened the first level on its way over the menu bar. The
    /// press that may follow means the same and must not close it again.
    passing: bool,
}
impl Default for State {
    fn default() -> Self {
        Self::CLOSED
    }
}

impl State {
    pub const CLOSED: Self = Self {
        levels: [Level {
            menu: 0,
            from: 0,
            first: 0,
        }; DEPTH],
        open: 0,
        at: 0,
        here: None,
        passing: false,
    };
    pub fn is_open(&self) -> bool {
        self.open != 0
    }
    /// The menu of the first open level.
    pub fn root(&self) -> Option<u32> {
        self.menus().next()
    }
    /// The open menus from the first level on.
    pub fn menus(&self) -> impl Iterator<Item = u32> + '_ {
        self.levels[..usize::from(self.open)].iter().map(|l| l.menu)
    }
    pub fn close(&mut self) -> bool {
        let was = self.is_open();
        *self = Self::CLOSED;
        was
    }
    /// Open `menu` at element `at`, or close it when it is open there already.
    pub fn toggle(&mut self, menu: u32, at: u32) {
        let again = self.root() == Some(menu) && self.at == at;
        self.close();
        if !again {
            self.open_at(menu, at);
        }
    }
    fn open_at(&mut self, menu: u32, at: u32) {
        self.close();
        self.at = at;
        self.push(menu, 0);
    }
    fn push(&mut self, menu: u32, from: u16) {
        if let Some(level) = self.levels.get_mut(usize::from(self.open)) {
            *level = Level {
                menu,
                from,
                first: 0,
            };
            self.open += 1;
        }
    }
    /// Close every level from `level` on.
    fn cut(&mut self, level: usize) -> bool {
        if level == 0 {
            return self.close();
        }
        let was = usize::from(self.open);
        if level >= was {
            return false;
        }
        self.open = level as u8;
        self.here = self.here.filter(|here| usize::from(here.0) < level);
        true
    }
    /// The menu bar's bindings: a title is selected while its menu is open. None
    /// for any other key.
    pub fn flag(&self, bar: &[Menu], key: u32) -> Option<bool> {
        let title = bar.iter().find(|m| m.open == key)?;
        Some(self.root() == Some(title.menu) && self.at == title.title)
    }

    /// Let the menus have an event before the application looks at it.
    pub fn event(&mut self, tree: &(impl Tree + ?Sized), event: &input::Event) -> Outcome {
        match event.kind {
            input::COMMAND if event.action != 0 => {
                self.close();
                Outcome::Command(Choice {
                    menu: 0,
                    index: 0,
                    action: event.action,
                })
            }
            input::ACTIVATE => self.press(tree, event),
            input::POINT => Outcome::Taken(self.point(tree, event)),
            input::FOCUS => match self.find(tree, event.element) {
                Some((level, index, _)) => Outcome::Taken(self.stand(level, index)),
                None => Outcome::Ignored,
            },
            input::EDIT if self.level(event.element).is_some() => {
                Outcome::Taken(self.key(tree, edit::key(event.value)))
            }
            _ => Outcome::Ignored,
        }
    }
    fn press(&mut self, tree: &(impl Tree + ?Sized), event: &input::Event) -> Outcome {
        if let Some(title) = tree.bar().iter().find(|m| m.title == event.element) {
            if core::mem::take(&mut self.passing) && self.at == title.title {
                return Outcome::Taken(false);
            }
            self.toggle(title.menu, title.title);
            return Outcome::Taken(true);
        }
        if !self.is_open() {
            return if event.action == CLOSE {
                Outcome::Taken(false)
            } else {
                Outcome::Ignored
            };
        }
        if event.action == CLOSE {
            return Outcome::Taken(self.cut(self.level(event.element).unwrap_or(0)));
        }
        if let Some((level, index, entry)) = self.find(tree, event.element) {
            if !entry.takes {
                return Outcome::Taken(false);
            }
            self.stand(level, index);
            if entry.menu != 0 {
                self.descend(level, index, entry.menu);
                return Outcome::Taken(true);
            }
            let menu = self.levels[level].menu;
            if entry.stays {
                self.cut(level + 1);
            } else {
                self.close();
            }
            return Outcome::Command(Choice {
                menu,
                index: usize::from(index),
                action: event.action,
            });
        }
        if matches!(event.action, input::WHEEL_UP | input::WHEEL_DOWN) {
            return Outcome::Taken(self.scroll(event));
        }
        // Something beside the menus, pressed before the person could see them.
        self.close();
        Outcome::Ignored
    }
    /// The pointer came to an entry or a title, stays there or has left it.
    fn point(&mut self, tree: &(impl Tree + ?Sized), event: &input::Event) -> bool {
        if !self.is_open() {
            return false;
        }
        if event.value == 0 {
            return self.here.take().is_some();
        }
        if let Some(title) = tree.bar().iter().find(|m| m.title == event.element) {
            // From one menu of the bar to the next, as with a press.
            let in_bar = tree.bar().iter().any(|m| m.title == self.at);
            if self.at == title.title || !in_bar || event.value != 1 {
                return self.here.take().is_some();
            }
            self.open_at(title.menu, title.title);
            self.passing = true;
            return true;
        }
        let Some((level, index, entry)) = self.find(tree, event.element) else {
            return false;
        };
        self.passing = false;
        let moved = entry.takes && self.stand(level, index);
        if event.value == 1 {
            return moved;
        }
        if entry.takes && entry.menu != 0 {
            self.descend(level, index, entry.menu) | moved
        } else {
            self.cut(level + 1) | moved
        }
    }
    fn stand(&mut self, level: usize, index: u16) -> bool {
        let here = Some((level as u8, index));
        core::mem::replace(&mut self.here, here) != here
    }
    /// Open the menu of entry `index`. True when it was not open yet.
    fn descend(&mut self, level: usize, index: u16, menu: u32) -> bool {
        let next = self.levels[..usize::from(self.open)].get(level + 1);
        if next.is_some_and(|l| (l.menu, l.from) == (menu, index)) {
            return self.cut(level + 2);
        }
        self.cut(level + 1);
        self.push(menu, index);
        true
    }
    /// A key that the open menus got, a `text_area::edit` value.
    fn key(&mut self, tree: &(impl Tree + ?Sized), key: i32) -> bool {
        let last = usize::from(self.open) - 1;
        let level = self.here.map_or(last, |here| usize::from(here.0));
        let index = self.here.map(|here| here.1);
        let menu = self.levels[level].menu;
        match key {
            edit::UP | edit::DOWN | edit::HOME | edit::END => {
                let near = around(tree, menu, index.unwrap_or(0));
                let to = match key {
                    edit::HOME => near.first,
                    edit::END => near.last,
                    edit::UP => near.before.filter(|_| index.is_some()).or(near.last),
                    _ => near.after.filter(|_| index.is_some()).or(near.first),
                };
                self.cut(level + 1) | to.is_some_and(|i| self.stand(level, i))
            }
            edit::RIGHT => {
                let inner = index
                    .and_then(|i| entry(tree, menu, i))
                    .filter(|e| e.takes && e.menu != 0);
                if let (Some(index), Some(inner)) = (index, inner) {
                    self.descend(level, index, inner.menu);
                    if let Some(first) = around(tree, inner.menu, 0).first {
                        self.stand(level + 1, first);
                    }
                    return true;
                }
                self.beside(tree, 1)
            }
            edit::LEFT if level != 0 => {
                let from = self.levels[level].from;
                self.cut(level);
                self.stand(level - 1, from);
                true
            }
            edit::LEFT => self.beside(tree, -1),
            _ => false,
        }
    }
    /// The next or the previous menu of the bar, with its first entry chosen.
    fn beside(&mut self, tree: &(impl Tree + ?Sized), step: isize) -> bool {
        let bar = tree.bar();
        let Some(at) = bar.iter().position(|m| m.title == self.at) else {
            return false;
        };
        let count = bar.len() as isize;
        let title = bar[(at as isize + step).rem_euclid(count) as usize];
        self.open_at(title.menu, title.title);
        if let Some(first) = around(tree, title.menu, 0).first {
            self.stand(0, first);
        }
        true
    }
    /// A press on the mark that says there are more entries above or below.
    fn scroll(&mut self, event: &input::Event) -> bool {
        let up = event.action == input::WHEEL_UP;
        for level in self.levels[..usize::from(self.open)].iter_mut() {
            // The mark's id says where its press leads.
            let to =
                (0..MAX_NODES as u16).find(|to| arrow_id(level.menu, up, *to) == event.element);
            if let Some(to) = to {
                level.first = to;
                self.here = None;
                return true;
            }
        }
        false
    }
    fn level(&self, element: u32) -> Option<usize> {
        (0..usize::from(self.open)).find(|level| level_id(*level) == element)
    }
    /// The entry that an element stands for. Its label is part of the id, so an
    /// element from before a change of the menu does not find another entry.
    fn find(&self, tree: &(impl Tree + ?Sized), element: u32) -> Option<(usize, u16, Kept)> {
        for (level, open) in self.levels[..usize::from(self.open)].iter().enumerate() {
            let (mut index, mut found) = (0, None);
            tree.entries(open.menu, &mut |e| {
                if found.is_none() && entry_id(open.menu, index, e.label) == element {
                    found = Some((level, index, Kept::of(&e)));
                }
                index += 1;
            });
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// Add the open menus to a bound view, by a layout of this same view, and
    /// give the entry in use the focus. While all are closed, only their
    /// accelerators are added, out of sight. The search visits up to 128
    /// distinct menus, starting at the bar and following enabled submenus
    /// in breadth-first order. Call it last, after setting the focus.
    pub fn show(
        &self,
        tree: &(impl Tree + ?Sized),
        view: &mut Document,
        layout: &Layout,
    ) -> Result<(), Error> {
        let at = self.place(view, layout);
        self.show_at(tree, view, layout.viewport, at)
    }
    /// Where the element is that the first level opens at.
    pub fn place(&self, view: &Document, layout: &Layout) -> Rect {
        view.nodes[..usize::from(view.len)]
            .iter()
            .position(|n| n.id == self.at)
            .map_or(Rect::default(), |i| layout.nodes[i].bounds)
    }
    /// [`State::show`] for a view that got the rows of its lists after the
    /// layout, with the [`State::place`] of the view before that.
    pub fn show_at(
        &self,
        tree: &(impl Tree + ?Sized),
        view: &mut Document,
        window: Rect,
        at: Rect,
    ) -> Result<(), Error> {
        let pattern = Pattern::find(view, window.width)?;
        if !self.is_open() {
            return accelerators(tree, view, &pattern);
        }
        let mut room = MAX_NODES - usize::from(view.len);
        // An entry of the level before, the box of that level, and whether the
        // levels have turned to the left.
        let (mut from, mut before, mut left) = (at, at, false);
        let mut focus = 0;
        for k in 0..usize::from(self.open) {
            let level = &self.levels[k];
            let next = self.levels[..usize::from(self.open)].get(k + 1);
            // Every later level still needs its box, an entry and two marks.
            let later = 4 * (usize::from(self.open) - k - 1);
            let size = Size::of(tree, level.menu, &pattern);
            let width = size.width.min(window.width);
            let place = if k == 0 {
                Place::first(at, width, &size, window, &pattern)
            } else {
                let right = before.right() - OVERLAP;
                let beside = before.x + OVERLAP - width as i32;
                let fits = [right + width as i32 <= window.right(), beside >= window.x];
                left = if left {
                    fits[1] || !fits[0]
                } else {
                    !fits[0] && fits[1]
                };
                Place {
                    x: if left { beside } else { right },
                    y: from.y,
                    space: window.height,
                    up: false,
                }
            };
            let x = place.x.min(window.right() - width as i32).max(window.x);
            // Entries come closer together before any is left out.
            let row = size.row(&pattern, place.space);
            let whole = size.height(&pattern, row) <= place.space;
            let here = self.here.filter(|here| usize::from(here.0) == k);
            let seen = next.map(|l| l.from).or(here.map(|here| here.1));
            let shown = size.shown(
                &pattern,
                row,
                if whole { u32::MAX } else { place.space },
                room.saturating_sub(later + 1),
                level.first,
                seen,
            );
            room = room.saturating_sub(shown.elements() + 1);
            let height = size.shown_height(&pattern, row, &shown) as i32;
            let top = if place.up {
                place.y - height
            } else {
                place.y.min(window.bottom() - height).max(window.y)
            };

            let mut popup = pattern.popup;
            popup.id = level_id(k);
            popup.state = 0;
            popup.action = CLOSE;
            for style in [&mut popup.style, &mut popup.narrow] {
                style.width = width as i16;
            }
            popup.set_popup_anchor((x - window.x).max(0) as u32, (top - window.y).max(0) as u32);
            let parent = push(view, popup)?;
            let mut y = top + pattern.inset as i32;
            let mut result = Ok(());
            let arrow = |view: &mut Document, y: &mut i32, up: bool| -> Result<(), Error> {
                let to = if up {
                    shown.first.saturating_sub(STEP)
                } else {
                    shown.first + STEP
                };
                let mut node = pattern.entry(parent);
                node.id = arrow_id(level.menu, up, to as u16);
                node.value = if up { item::ABOVE } else { item::BELOW };
                node.action = if up {
                    input::WHEEL_UP
                } else {
                    input::WHEEL_DOWN
                };
                pattern.lower(view, &mut node, row, false);
                push(view, node)?;
                *y += row as i32;
                Ok(())
            };
            if shown.above {
                arrow(view, &mut y, true)?;
            }
            let mut index = 0usize;
            tree.entries(level.menu, &mut |e| {
                let i = index;
                index += 1;
                if result.is_err() || i < shown.first || i >= shown.first + shown.count {
                    return;
                }
                if e.is_line() {
                    let mut line = pattern.line;
                    line.id = entry_id(level.menu, i as u16, "");
                    line.parent = parent;
                    result = push(view, line).map(|_| ());
                    y += pattern.line_height as i32;
                    return;
                }
                let mut node = pattern.entry(parent);
                node.id = entry_id(level.menu, i as u16, e.label);
                node.action = if e.menu != 0 { MORE } else { e.action };
                node.value = if e.menu != 0 { item::MORE } else { 0 }
                    | if e.checked { item::CHECKED } else { 0 };
                if e.disabled {
                    node.state |= state::DISABLED;
                }
                if next.is_some_and(|l| usize::from(l.from) == i) {
                    // Its menu is open.
                    node.state |= state::SELECTED;
                    from = Rect {
                        x,
                        y,
                        width,
                        height: row,
                    };
                }
                let chosen = here.is_some_and(|here| usize::from(here.1) == i) && e.takes();
                if chosen {
                    focus = node.id;
                }
                pattern.lower(view, &mut node, row, chosen);
                result = push(view, node).and_then(|at| write(view, at, &e));
                y += row as i32;
            });
            result?;
            if shown.below {
                arrow(view, &mut y, false)?;
            }
            before = Rect {
                x,
                y: top,
                width,
                height: 0,
            };
            if next.is_some() && from == at {
                from = before;
            }
        }
        if focus != 0 {
            view.set_focus(focus);
        }
        Ok(())
    }
}

/// Notices that the pointer stays on an entry. The runtime of an application
/// gives it every event, and sends the application the one that it returns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rest(Option<(input::Event, u64)>);
impl Rest {
    pub const EMPTY: Self = Self(None);
    pub fn event(&mut self, event: &input::Event, now: u64) {
        self.0 = (event.kind == input::POINT && event.value == 1)
            .then_some((*event, now.saturating_add(REST_MS)));
    }
    pub fn cancel(&mut self) {
        self.0 = None;
    }
    /// Once, when the pointer has stayed long enough.
    pub fn due(&mut self, now: u64) -> Option<input::Event> {
        let (event, _) = self.0.take_if(|(_, due)| now >= *due)?;
        Some(input::Event { value: 2, ..event })
    }
    /// Time to wait for it. None while nothing can come.
    pub fn interval_us(&self, now: u64) -> Option<u64> {
        self.0
            .map(|(_, due)| due.saturating_sub(now).saturating_mul(1000).max(1))
    }
}

/// What is kept of an entry once its strings are gone.
#[derive(Clone, Copy)]
struct Kept {
    menu: u32,
    takes: bool,
    stays: bool,
}
impl Kept {
    fn of(e: &Entry<'_>) -> Self {
        Self {
            menu: e.menu,
            takes: e.takes(),
            stays: e.stays,
        }
    }
}
fn entry(tree: &(impl Tree + ?Sized), menu: u32, index: u16) -> Option<Kept> {
    let (mut i, mut found) = (0, None);
    tree.entries(menu, &mut |e| {
        if i == index {
            found = Some(Kept::of(&e));
        }
        i += 1;
    });
    found
}
/// Where the keyboard can go from entry `index` of a menu.
#[derive(Default)]
struct Around {
    first: Option<u16>,
    before: Option<u16>,
    after: Option<u16>,
    last: Option<u16>,
}
fn around(tree: &(impl Tree + ?Sized), menu: u32, index: u16) -> Around {
    let (mut i, mut found) = (0, Around::default());
    tree.entries(menu, &mut |e| {
        if e.takes() {
            found.first.get_or_insert(i);
            found.last = Some(i);
            if i < index {
                found.before = Some(i);
            } else if i > index {
                found.after.get_or_insert(i);
            }
        }
        i += 1;
    });
    found
}

const fn numbered(name: &str, numbers: &[u32]) -> u32 {
    let mut result = symbol(name);
    let mut i = 0;
    while i < numbers.len() {
        result = hash(result, &numbers[i].to_le_bytes());
        i += 1;
    }
    if result == 0 {
        1
    } else {
        result
    }
}
fn level_id(level: usize) -> u32 {
    numbered("menu-level", &[level as u32])
}
fn entry_id(menu: u32, index: u16, label: &str) -> u32 {
    hash(
        numbered("menu-entry", &[menu, u32::from(index)]),
        label.as_bytes(),
    )
    .max(1)
}
fn arrow_id(menu: u32, up: bool, to: u16) -> u32 {
    numbered("menu-arrow", &[menu, up as u32, u32::from(to)])
}

fn push(view: &mut Document, node: Node) -> Result<u16, Error> {
    let index = view.len;
    *view.nodes.get_mut(usize::from(index)).ok_or(Error::Limit)? = node;
    view.len += 1;
    Ok(index)
}
/// The text of an entry's element: its label, its keys and its icon.
fn write(view: &mut Document, index: u16, e: &Entry<'_>) -> Result<(), Error> {
    use core::fmt::Write;
    let mut text = crate::text_model::Text::EMPTY;
    let written = if e.icon.is_empty() && e.keys.is_empty() {
        text.write_str(e.label)
    } else if e.icon.is_empty() {
        write!(text, "{}\t{}", e.label, e.keys)
    } else {
        write!(text, "{}\t{}\t{}", e.label, e.keys, e.icon)
    };
    written.map_err(|_| Error::Text)?;
    view.set_text(usize::from(index), text.as_str())
}

/// The commands that the keyboard sends without knowing who takes them. The last
/// two are Ctrl+A and Delete while no text is being written.
const ACCELERATORS: [u32; input::COMMANDS.len() + 5] = {
    let mut all = [0; input::COMMANDS.len() + 5];
    let mut i = 0;
    while i < input::COMMANDS.len() {
        all[i] = symbol(input::COMMANDS[i]);
        i += 1;
    }
    all[i] = symbol("open");
    all[i + 1] = symbol("save");
    all[i + 2] = symbol("save-as");
    all[i + 3] = symbol("select-all");
    all[i + 4] = symbol("delete-selection");
    all
};
/// While the menus are closed, a hidden one holds the entries that the keyboard
/// can reach, from every level of the tree.
fn accelerators(
    tree: &(impl Tree + ?Sized),
    view: &mut Document,
    pattern: &Pattern,
) -> Result<(), Error> {
    const MENUS: usize = 128;
    let mut menus = [0; MENUS];
    let mut count = 0;
    let mut ready = [false; ACCELERATORS.len()];
    let add = |menus: &mut [u32; MENUS], count: &mut usize, menu: u32| {
        if menu != 0 && *count < MENUS && !menus[..*count].contains(&menu) {
            menus[*count] = menu;
            *count += 1;
        }
    };
    for title in tree.bar() {
        add(&mut menus, &mut count, title.menu);
    }
    let mut at = 0;
    while at < count {
        tree.entries(menus[at], &mut |e| {
            if e.disabled {
                return;
            }
            add(&mut menus, &mut count, e.menu);
            if let Some(i) = ACCELERATORS.iter().position(|a| *a == e.action) {
                ready[i] = true;
            }
        });
        at += 1;
    }
    if !ready.contains(&true) {
        return Ok(());
    }
    let mut popup = pattern.popup;
    popup.id = level_id(0);
    popup.state = state::HIDDEN;
    let parent = push(view, popup)?;
    for (action, _) in ACCELERATORS.iter().zip(ready).filter(|(_, ready)| *ready) {
        let mut node = pattern.entry(parent);
        node.id = numbered("menu-accelerator", &[*action]);
        node.action = *action;
        push(view, node)?;
    }
    Ok(())
}

/// The elements that menus are made from, and their sizes in this window.
struct Pattern {
    popup: Node,
    item: Node,
    line: Node,
    font: u16,
    row: u32,
    line_height: u32,
    /// Border and padding of a menu on one side.
    inset: u32,
}
impl Pattern {
    fn find(view: &Document, width: u32) -> Result<Self, Error> {
        let nodes = &view.nodes[..usize::from(view.len)];
        let popup = nodes
            .iter()
            .position(|n| n.id == PATTERN && n.kind == Kind::Popup)
            .ok_or(Error::Structure)?;
        let child = |kind| {
            nodes
                .iter()
                .position(|n| n.kind == kind && usize::from(n.parent) == popup)
                .ok_or(Error::Structure)
        };
        let (item, line) = (child(Kind::MenuItem)?, child(Kind::Separator)?);
        let height = |style: Style, auto: u32| match style.height {
            u16::MAX => auto,
            height => u32::from(height),
        };
        let style = view.resolved_style(item, width);
        let bare = |index: usize| Node {
            bindings: [0; 6],
            action: 0,
            state: 0,
            text_len: 0,
            ..nodes[index]
        };
        Ok(Self {
            popup: bare(popup),
            item: bare(item),
            line: bare(line),
            font: style.font_size,
            row: height(style, u32::from(style.font_size) * 2),
            line_height: height(view.resolved_style(line, width), 1),
            inset: view.insets(view.resolved_style(popup, width))[0],
        })
    }
    /// The lowest entries whose words do not touch.
    fn least_row(&self) -> u32 {
        (u32::from(self.font) * 3 / 2).min(self.row)
    }
    fn entry(&self, parent: u16) -> Node {
        Node {
            parent,
            value: 0,
            ..self.item
        }
    }
    /// Give an entry another height than the usual one. Every state has a style
    /// of its own, shared by all entries, so the style of the state that this
    /// one is in becomes its only one.
    fn lower(&self, view: &Document, node: &mut Node, row: u32, focused: bool) {
        if row == self.row {
            return;
        }
        let bits = node.state | if focused { state::FOCUSED } else { 0 };
        let combination = usize::from((bits >> 1) & 7);
        let mut styles = [node.style, node.narrow];
        for (narrow, style) in styles.iter_mut().enumerate() {
            let own = combination
                .checked_sub(1)
                .map(|c| node.state_styles[narrow * 7 + c])
                .filter(|index| *index != NO_STATE_STYLE)
                .map(|index| view.state_styles[usize::from(index)]);
            *style = own.unwrap_or(*style);
            style.height = row as u16;
            let inherited = &mut node.inherited[narrow * 8..][..8];
            let flags = inherited[combination];
            inherited.fill(flags);
        }
        [node.style, node.narrow] = styles;
        node.state_styles.fill(NO_STATE_STYLE);
    }
}

/// What a menu needs: its width, and how many entries and lines it has.
struct Size {
    width: u32,
    rows: u32,
    lines: u32,
    /// Which places are lines, for the first 256.
    is_line: [u32; MAX_NODES / 32],
}
impl Size {
    fn of(tree: &(impl Tree + ?Sized), menu: u32, pattern: &Pattern) -> Self {
        let columns = Columns::of(pattern.font);
        let mut size = Self {
            width: columns.least,
            rows: 0,
            lines: 0,
            is_line: [0; MAX_NODES / 32],
        };
        tree.entries(menu, &mut |e| {
            let i = (size.rows + size.lines) as usize;
            if e.is_line() {
                if let Some(word) = size.is_line.get_mut(i / 32) {
                    *word |= 1 << (i % 32);
                }
                size.lines += 1;
                return;
            }
            size.rows += 1;
            size.width = size.width.max(columns.width(&e, pattern.font));
        });
        size.width += 2 * pattern.inset;
        size
    }
    fn height(&self, pattern: &Pattern, row: u32) -> u32 {
        2 * pattern.inset + self.rows * row + self.lines * pattern.line_height
    }
    /// The height of an entry with which the menu fits in `space`: at least so
    /// much that its words do not touch, or the usual one if that is too much.
    fn row(&self, pattern: &Pattern, space: u32) -> u32 {
        let least = pattern.least_row();
        let rest = space.saturating_sub(self.height(pattern, 0));
        match rest / self.rows.max(1) {
            row if row >= least => row.min(pattern.row),
            _ => pattern.row,
        }
    }
    /// The height of a part of the menu, with the marks at its ends.
    fn shown_height(&self, pattern: &Pattern, row: u32, shown: &Shown) -> u32 {
        let lines = (shown.first..shown.first + shown.count)
            .filter(|i| {
                let word = self.is_line.get(i / 32).copied().unwrap_or(0);
                word >> (i % 32) & 1 != 0
            })
            .count() as u32;
        let rows = shown.elements() as u32 - lines;
        2 * pattern.inset + rows * row + lines * pattern.line_height
    }
    /// The part of the menu to show in `space` pixels and `elements` elements,
    /// from about `first` on and with entry `seen` in it.
    fn shown(
        &self,
        pattern: &Pattern,
        row: u32,
        space: u32,
        elements: usize,
        first: u16,
        seen: Option<u16>,
    ) -> Shown {
        let all = (self.rows + self.lines) as usize;
        let fits = |shown: &Shown| {
            shown.elements() <= elements && self.shown_height(pattern, row, shown) <= space
        };
        let from = |first: usize| {
            let mut shown = Shown {
                first,
                count: 0,
                above: first != 0,
                below: false,
            };
            loop {
                let more = Shown {
                    count: shown.count + 1,
                    below: first + shown.count + 1 < all,
                    ..shown
                };
                if first + shown.count >= all || !fits(&more) {
                    // At least one, however low the window is.
                    if shown.count == 0 && first < all {
                        return more;
                    }
                    return shown;
                }
                shown = more;
            }
        };
        let mut shown = from(usize::from(first).min(all.saturating_sub(1)));
        if let Some(seen) = seen.map(usize::from) {
            if seen < shown.first {
                shown = from(seen);
            }
            while seen >= shown.first + shown.count && shown.first + 1 < all {
                shown = from(shown.first + 1);
            }
        }
        // No empty room at the end while there are entries above.
        while shown.first != 0 && !shown.below {
            let more = from(shown.first - 1);
            if more.first + more.count < all {
                break;
            }
            shown = more;
        }
        shown
    }
}
#[derive(Clone, Copy)]
struct Shown {
    first: usize,
    count: usize,
    above: bool,
    below: bool,
}
impl Shown {
    fn elements(&self) -> usize {
        self.count + usize::from(self.above) + usize::from(self.below)
    }
}
/// Where a level goes, and how tall it can be there.
struct Place {
    x: i32,
    /// Its top, or its bottom when it grows `up`.
    y: i32,
    space: u32,
    up: bool,
}
impl Place {
    /// Of the first level: below its title or button, above it, or beside it.
    /// Entries as tall as usual are better than closer ones, and those are better
    /// than a menu that does not show all of them.
    fn first(at: Rect, width: u32, size: &Size, window: Rect, pattern: &Pattern) -> Self {
        let below = at.bottom() + BELOW;
        let above = at.y - BELOW;
        let under = (window.bottom() - below).max(0) as u32;
        let over = (above - window.y).max(0) as u32;
        let tall = at.height > 4 * pattern.row;
        let down = Self {
            x: at.x,
            y: below,
            space: under,
            up: false,
        };
        let up = Self {
            y: above,
            space: over,
            up: true,
            ..down
        };
        let least = size.height(pattern, pattern.least_row());
        if !tall {
            for height in [size.height(pattern, pattern.row), least] {
                if height <= under {
                    return down;
                }
                if height <= over {
                    return up;
                }
            }
        }
        let right = at.right() + BELOW;
        let left = at.x - BELOW - width as i32;
        let x = if right + width as i32 <= window.right() {
            Some(right)
        } else {
            (left >= window.x).then_some(left)
        };
        // Beside a title it would hide the menu bar and hardly show more.
        let low = under.max(over) * 3 < window.height * 2;
        match x {
            Some(x) if tall || low => Self {
                x,
                y: at.y,
                space: window.height,
                up: false,
            },
            _ if under >= over => down,
            _ => up,
        }
    }
}

/// The columns of an entry, in pixels from its left edge: an icon or a check
/// mark, the label, and at the right the keys or the mark of a menu.
struct Columns {
    icon: u32,
    side: u32,
    label: u32,
    gap: u32,
    end: u32,
    least: u32,
}
impl Columns {
    fn of(font: u16) -> Self {
        let scaled = |pixels: u32| pixels * u32::from(font) / 16;
        Self {
            icon: scaled(12),
            side: scaled(16).max(16),
            label: scaled(40),
            gap: scaled(32),
            end: scaled(12),
            least: scaled(180),
        }
    }
    fn width(&self, e: &Entry<'_>, font: u16) -> u32 {
        let right = if e.menu != 0 {
            self.gap + self.side / 2
        } else if !e.keys.is_empty() {
            self.gap + ui_font_text_width(e.keys, font)
        } else {
            0
        };
        self.label + ui_font_text_width(e.label, font) + right + self.end
    }
}
/// The parts of an entry's text: its label, its keys and its icon.
fn parts(text: &str) -> [&str; 3] {
    let mut rest = text.splitn(3, '\t');
    core::array::from_fn(|_| rest.next().unwrap_or(""))
}
/// What somebody who reads the window is told: the label and the keys.
pub(crate) fn label(text: &str) -> &str {
    match text.match_indices('\t').nth(1) {
        Some((end, _)) => text[..end].trim_end_matches('\t'),
        None => text,
    }
}
/// Whether an image of the application is the one an entry means by `name`.
fn is_icon(set: &ImageSet, name: &str) -> bool {
    set.name == name || set.name.strip_prefix(icons::PREFIX) == Some(name)
}
/// Draw one entry in its box. `soft` is the colour of its keys.
pub(crate) fn paint(
    painter: &mut (impl Painter + ?Sized),
    r: Rect,
    text: &str,
    value: u16,
    (font, color, soft): (u16, u32, u32),
    images: &[ImageSet],
    clip: Rect,
) {
    let columns = Columns::of(font);
    // An icon that is not one of the masks has colours of its own.
    let mut mark = |x: i32, set: &ImageSet, side: u32| {
        let Some(image) = set.fit(side, side) else {
            return;
        };
        let (width, height) = (u32::from(image.width), u32::from(image.height));
        let at = Rect {
            x: x + (side as i32 - width as i32) / 2,
            y: r.y + (r.height as i32 - height as i32).div_euclid(2),
            width,
            height,
        };
        if set.name.starts_with(crate::image::TINT_PREFIX) {
            painter.tinted_image(at, image, color, 255, clip);
        } else {
            painter.image(at, image, clip);
        }
    };
    let middle = r.x + (r.width.saturating_sub(columns.side) / 2) as i32;
    if value & item::ABOVE != 0 {
        return mark(middle, &marks::ICONS[MARK_ABOVE], columns.side);
    }
    if value & item::BELOW != 0 {
        return mark(middle, &marks::ICONS[MARK_BELOW], columns.side);
    }
    let [label, keys, icon] = parts(text);
    let left = r.x + columns.icon as i32;
    if value & item::CHECKED != 0 {
        mark(left, &marks::ICONS[MARK_CHECK], columns.side);
    } else if let Some(set) = images.iter().find(|set| is_icon(set, icon)) {
        mark(left, set, columns.side);
    }
    let end = r.right() - columns.end as i32;
    let mut room = end;
    if value & item::MORE != 0 {
        // The drawing has clear space at its sides.
        let x = end - columns.side as i32 + columns.side as i32 / 4;
        mark(x, &marks::ICONS[MARK_MORE], columns.side);
        room = x;
    }
    let y = r.y + (r.height as i32 - i32::from(font)).div_euclid(2);
    let line = |x: i32, right: i32| Rect {
        x,
        y,
        width: (right - x).max(0) as u32,
        height: (r.bottom() - y).max(0) as u32,
    };
    if !keys.is_empty() {
        let x = end - ui_font_text_width(keys, font) as i32;
        painter.text(line(x, r.right()), keys, font, soft, clip);
        room = x - columns.end as i32;
    }
    // A label too long for the window ends before the keys.
    let at = line(r.x + columns.label as i32, room);
    painter.text(at, label, font, color, clip.intersect(at));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_follow_the_markup_convention() {
        let m = Menu::named("file");
        assert_eq!(m.title, symbol("menu-file"));
        assert_eq!(m.menu, symbol("file-menu"));
        assert_eq!(m.open, symbol("file-menu-open"));
    }
    #[test]
    fn a_reader_gets_the_label_and_the_keys() {
        assert_eq!(label("Open\tCtrl+O\topen"), "Open\tCtrl+O");
        assert_eq!(label("Export\t\texport"), "Export");
        assert_eq!(label("Export"), "Export");
        assert_eq!(parts("Export\t\texport"), ["Export", "", "export"]);
    }
}
