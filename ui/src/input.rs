//! Bounded owner event queue. Admission never grants input authority.
use crate::{layout::Rect, text_area::edit, Action, Document, Error, Identity};
pub const CAPACITY: usize = 16;

pub const ACTIVATE: u32 = 1;
pub const FOCUS: u32 = 2;
pub const SCROLL: u32 = 3;
pub const TEXT: u32 = 4;
pub const ERASE: u32 = 5;
/// A `ui-slider` position, 0..=10000 basis points, carrying the slider's
/// action. A press sends one; a drag sends one per changed position. Nothing says
/// that the slider was let go: an undo step holds all that follow each other.
pub const VALUE: u32 = 6;
/// Enter (1) or leave/dismiss (0) a help icon. No motion coordinates or action.
pub const HOVER: u32 = 7;
/// A press on a `ui-text-area`'s lines: the byte offset in its shown part
/// nearest to the pointer. The application moves its caret there and takes
/// focus; the host never edits the text.
pub const CARET: u32 = 8;
/// The pointer dragged over a `ui-text-area` after a press: the offset the
/// selection now runs to from where the press put the caret.
pub const SELECT: u32 = 9;
/// An editing key for the focused `ui-text-area`: `text_area::edit` values.
pub const EDIT: u32 = 10;
/// A keyboard command for a menu item in a closed menu (its accelerator).
/// It carries the item's action; applications treat it as an activation.
pub const COMMAND: u32 = 11;
/// Primary button positions inside an actionable image's content box.
/// A release completes a click on the same image, action and window incarnation.
pub const IMAGE_PRESS: u32 = 12;
pub const IMAGE_RELEASE: u32 = 13;
/// Passive tracking on images with track-pointer. Enter and move carry
/// content coordinates. Leave carries no position and never activates.
pub const IMAGE_ENTER: u32 = 14;
pub const IMAGE_MOVE: u32 = 15;
pub const IMAGE_LEAVE: u32 = 16;
/// A held primary button on an image with drag-pointer. Coordinates stay
/// relative to the captured content even if the pointer is over another node.
pub const IMAGE_DRAG: u32 = 17;
/// Abandon a captured drag. This has no coordinates and is never a release.
pub const IMAGE_CANCEL: u32 = 18;
/// A key for an image with key-input: `keys::Press::decode(event.value)`.
pub const KEY: u32 = 19;
/// The pointer over an open menu: it came to an entry or a title of the menu
/// bar (1) or went away (0). The runtime adds that it stays there (2). An
/// application gives the event to `menu::State`; it activates nothing.
pub const POINT: u32 = 20;
/// `edit::CUT`, `COPY` or `PASTE` of `text_area` for the focused
/// `ui-text-input`. The runtime does it: the application gets `TEXT` for what is
/// pasted and `ERASE` for what is cut.
pub const FIELD: u32 = 21;
/// The secondary button on an element with `context-menu`: the program opens its
/// menu there. `Event::image_position` is the place in the content box of the
/// element, and in the text box of a text area. A menu that is open stays until
/// the program shows another one.
pub const CONTEXT: u32 = 22;

/// Keys for a drawing surface, a game or any other image that opts in with
/// `key-input`. They arrive only after text fields, menus, focused controls
/// and declared commands had their turn, so ordinary keyboard use of a window
/// stays the same. There are no key releases.
pub mod keys {
    use crate::text_area::edit;
    /// Held while a pointer event on the same image happened. See
    /// `Event::modifiers`.
    pub const SHIFT: u8 = 1;
    pub const CONTROL: u8 = 2;
    pub const ALT: u8 = 4;

    const CHORD: i32 = 1 << 24;
    const EDIT: i32 = 2 << 24;
    const NAMED: i32 = 3 << 24;
    const PLAIN: i32 = 4 << 24;
    const HELD: i32 = 5 << 24;

    /// A key that means something else together with others.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Named {
        Enter,
        PageUp,
        PageDown,
        /// Only while nothing in the window has the focus: otherwise it moves on.
        Tab,
        /// A function key, 1 to 12.
        F(u8),
    }
    impl Named {
        const fn code(self) -> i32 {
            match self {
                Self::Enter => 1,
                Self::PageUp => 2,
                Self::PageDown => 3,
                Self::Tab => 4,
                Self::F(number) => 16 + number as i32,
            }
        }
        fn from_code(code: i32) -> Option<Self> {
            Some(match code {
                1 => Self::Enter,
                2 => Self::PageUp,
                3 => Self::PageDown,
                4 => Self::Tab,
                17..=28 => Self::F((code - 16) as u8),
                _ => return None,
            })
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Press {
        /// A typed character. Letters come in the case that was typed.
        Character(char),
        /// Ctrl with this character, for chords the platform has no command
        /// for. Shift shows in the character: `'D'` is Ctrl+Shift+D.
        Chord(char),
        /// An arrow, Home, End, Delete or Ctrl+A: a `text_area::edit` value.
        Edit(i32),
        /// The index in `COMMANDS` of a command no control declares.
        Command(u8),
        Enter,
        Escape,
        Backspace,
        PageUp,
        PageDown,
        /// Enter, Page Up or Page Down with [`SHIFT`], [`CONTROL`] or [`ALT`], or a
        /// function key with or without them. Only for an image with
        /// `key-input="all"`, and also while a text is being written, as with
        /// `Chord`. F2, F3, Shift+F3 and F5 are commands of the platform. Shift with
        /// Page Up or Page Down is an `Edit` value.
        ///
        /// Tab, alone or with [`SHIFT`], comes while nothing in the window has the
        /// focus. Give the focus to a control with another key, such as F6: from
        /// there Tab goes from control to control.
        Held(Named, u8),
    }
    impl Press {
        pub const CUT: Self = Self::named("cut");
        pub const COPY: Self = Self::named("copy");
        pub const PASTE: Self = Self::named("paste");
        /// Ctrl+Shift+C, for a copy in another way.
        pub const COPY_SPECIAL: Self = Self::Chord('C');
        /// Ctrl+Shift+V, for a paste in another way.
        pub const PASTE_SPECIAL: Self = Self::Chord('V');
        /// The command of `COMMANDS` with this name, which has to be there.
        pub const fn named(name: &str) -> Self {
            let (name, mut index) = (crate::symbol(name), 0);
            while crate::symbol(super::COMMANDS[index]) != name {
                index += 1;
            }
            Self::Command(index as u8)
        }
        /// The key for the clipboard by the action of a control or a menu entry.
        pub fn clipboard(action: u32) -> Option<Self> {
            let special = [Self::COPY_SPECIAL, Self::PASTE_SPECIAL];
            let mut all = [Self::CUT, Self::COPY, Self::PASTE]
                .into_iter()
                .chain(special);
            all.find(|press| press.action() == action)
        }
        /// The action of a command or of a key for the clipboard, 0 for other keys.
        pub fn action(self) -> u32 {
            match self {
                Self::COPY_SPECIAL => crate::symbol("copy-special"),
                Self::PASTE_SPECIAL => crate::symbol("paste-special"),
                Self::Command(index) => crate::symbol(super::COMMANDS[usize::from(index)]),
                _ => 0,
            }
        }
        pub const fn encode(self) -> i32 {
            match self {
                Self::Character(c) => c as i32,
                Self::Chord(c) => CHORD | c as i32,
                Self::Edit(value) => EDIT | value,
                Self::Command(index) => NAMED | index as i32,
                Self::Enter => PLAIN,
                Self::Escape => PLAIN + 1,
                Self::Backspace => PLAIN + 2,
                Self::PageUp => PLAIN + 3,
                Self::PageDown => PLAIN + 4,
                Self::Held(key, modifiers) => HELD | key.code() << 8 | modifiers as i32,
            }
        }
        pub fn decode(value: i32) -> Option<Self> {
            let low = value & 0x00ff_ffff;
            let character = || char::from_u32(low as u32).filter(|c| !c.is_control());
            Some(match value - low {
                0 => Self::Character(character()?),
                CHORD => Self::Chord(character()?),
                EDIT if edit::valid(low) => Self::Edit(low),
                NAMED if (low as usize) < super::COMMANDS.len() => Self::Command(low as u8),
                PLAIN => match low {
                    0 => Self::Enter,
                    1 => Self::Escape,
                    2 => Self::Backspace,
                    3 => Self::PageUp,
                    4 => Self::PageDown,
                    _ => return None,
                },
                HELD if low & 0xff & !i32::from(SHIFT | CONTROL | ALT) == 0 => {
                    Self::Held(Named::from_code(low >> 8)?, low as u8)
                }
                _ => return None,
            })
        }
    }
}

/// Platform editing commands, by the action a control declares to take one:
/// the keyboard sends `Key::Shortcut(symbol(COMMANDS[i]))`. A visible control
/// with that action takes it, or else a menu item in a closed menu.
///
/// `cut`, `copy` and `paste` belong first to the text field or area that has the
/// focus, as `EDIT` or [`FIELD`]. The system lets a program use the
/// clipboard only after one of them, or after a press on a control with that
/// action ([`Event::clipboard`]).
///
/// `copy-special` and `paste-special` do it in another way than Ctrl+C and Ctrl+V: all
/// layers, or the text without its look. They are no commands here: a control or a menu
/// entry can have them, and an image with `key-input` gets Ctrl+Shift+C and Ctrl+Shift+V
/// as [`keys::Press::COPY_SPECIAL`] and [`keys::Press::PASTE_SPECIAL`].
///
/// `rename-selection` is F2. Ctrl+A and Delete belong to the text that has the
/// focus; where nothing is being written they press the control or the menu
/// item with the action `select-all` or `delete-selection`.
pub const COMMANDS: [&str; 19] = [
    "undo",
    "redo",
    "find",
    "replace",
    "go-to-line",
    "new",
    "close-tab",
    "next-tab",
    "previous-tab",
    "find-next",
    "find-previous",
    "insert-date",
    "zoom-in",
    "zoom-out",
    "zoom-reset",
    "cut",
    "copy",
    "paste",
    "rename-selection",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum PointerPhase {
    Press = 0,
    Move = 1,
    Release = 2,
    Cancel = 3,
    Context = 4,
    /// One step of the mouse wheel, away from the person.
    WheelUp = 5,
    /// One step toward the person.
    WheelDown = 6,
}
impl PointerPhase {
    pub fn decode(value: u64) -> Option<Self> {
        Some(match value {
            0 => Self::Press,
            1 => Self::Move,
            2 => Self::Release,
            3 => Self::Cancel,
            4 => Self::Context,
            5 => Self::WheelUp,
            6 => Self::WheelDown,
            _ => return None,
        })
    }
}
/// A step of the mouse wheel over the focused window presses the visible control
/// with this `action`, wherever in the window the pointer is.
pub const WHEEL_UP: u32 = crate::symbol("wheel-up");
pub const WHEEL_DOWN: u32 = crate::symbol("wheel-down");
/// The same with Shift held, for what is wider than the window.
pub const WHEEL_LEFT: u32 = crate::symbol("wheel-left");
pub const WHEEL_RIGHT: u32 = crate::symbol("wheel-right");
/// The press that a step of the wheel stands for, if a control asks for one. With
/// Ctrl it is the command `zoom-in` or `zoom-out`.
pub fn wheel_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    phase: PointerPhase,
    modifiers: u8,
) -> Option<Event> {
    let up = match phase {
        PointerPhase::WheelUp => true,
        PointerPhase::WheelDown => false,
        _ => return None,
    };
    let action = if modifiers & keys::CONTROL != 0 {
        crate::symbol(if up { "zoom-in" } else { "zoom-out" })
    } else if modifiers & keys::SHIFT != 0 {
        if up {
            WHEEL_LEFT
        } else {
            WHEEL_RIGHT
        }
    } else if up {
        WHEEL_UP
    } else {
        WHEEL_DOWN
    };
    key_event(view, scene, target, Key::Shortcut(action))
}
#[derive(Clone, Copy)]
struct ScrollCapture {
    target: Identity,
    element: u32,
    track: crate::layout::Rect,
    grab: i32,
}
/// A pressed slider follows the pointer until release, through new content
/// revisions of the same window; it reads the slider's current geometry.
/// A press on a text area's lines selects text by the same rule, and one on
/// its position strip moves the strip's thumb.
#[derive(Clone, Copy)]
struct SliderCapture {
    target: Identity,
    element: u32,
    last: i32,
    kind: u32,
}
#[derive(Clone, Copy)]
struct ImageCapture {
    // Clicks keep their press position. Drags keep their last position.
    event: Event,
    drag: bool,
}
/// A scroll gesture may follow new content revisions of the same window, but
/// never a new owner/incarnation, another element, or changed track geometry.
pub struct Pointer {
    capture: Option<ScrollCapture>,
    slider: Option<SliderCapture>,
    image_press: Option<ImageCapture>,
}
impl Pointer {
    pub const EMPTY: Self = Self {
        capture: None,
        slider: None,
        image_press: None,
    };
    pub fn captured(&self) -> bool {
        self.capture.is_some() || self.slider.is_some() || self.image_press.is_some()
    }
    pub fn cancel(&mut self) {
        self.capture = None;
        self.slider = None;
        self.image_press = None;
    }
    /// Cancel all capture. A still-live drag target gets a terminal event.
    /// Use plain cancel() instead when tearing down a window with no recipient.
    pub fn cancel_event(&mut self, view: &Document, target: Identity) -> Option<Event> {
        let capture = self.image_press;
        self.cancel();
        let last = capture.filter(|c| c.drag)?.event;
        if !last.target.same_window(target) {
            return None;
        }
        let event = Event {
            target,
            kind: IMAGE_CANCEL,
            value: 0,
            ..last
        };
        event.validate(target, view).ok()?;
        Some(event)
    }
    pub fn event(
        &mut self,
        view: &Document,
        scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
        target: Identity,
        phase: PointerPhase,
        x: i32,
        y: i32,
    ) -> Option<Event> {
        if matches!(phase, PointerPhase::Cancel | PointerPhase::Context) {
            return self.cancel_event(view, target);
        }
        if matches!(phase, PointerPhase::WheelUp | PointerPhase::WheelDown) {
            return None;
        }
        if phase == PointerPhase::Press {
            self.cancel();
            // An open menu takes the press: nothing beneath it scrolls.
            let menu = menu_holds(view, scene, x, y);
            for i in (0..view.len as usize).rev().filter(|_| !menu) {
                let Some(bar) = scene.scrollbar(i) else {
                    continue;
                };
                if !bar.track.intersect(scene.scrollbar_clip(i)).contains(x, y) {
                    continue;
                }
                self.capture = Some(ScrollCapture {
                    target,
                    element: view.nodes[i].id,
                    track: bar.track,
                    grab: if bar.thumb.contains(x, y) {
                        y - bar.thumb.y
                    } else {
                        bar.thumb.height as i32 / 2
                    },
                });
                return self.scroll(view, scene, target, y);
            }
            let event = pointer_event(view, scene, target, x, y);
            if let Some(press) = event.filter(|e| e.kind == IMAGE_PRESS) {
                let drag = view.nodes[..view.len as usize]
                    .iter()
                    .any(|n| n.id == press.element && n.state & crate::state::DRAG_POINTER != 0);
                if drag || !menu {
                    self.image_press = Some(ImageCapture { event: press, drag });
                }
            }
            if menu {
                return event;
            }
            if event.is_none() {
                return written(view, target, edit::AWAY);
            }
            if let Some(e) = event.filter(|e| matches!(e.kind, VALUE | CARET)) {
                self.slider = Some(SliderCapture {
                    target,
                    element: e.element,
                    last: e.value,
                    // A text area's horizontal scrollbar follows the pointer's x.
                    kind: if e.kind == CARET {
                        SELECT
                    } else if e.value >= crate::text_area::HORIZONTAL_SCROLL_EVENT_BASE {
                        SCROLL
                    } else {
                        VALUE
                    },
                });
            }
            return event;
        }
        if let Some(capture) = self.image_press {
            if capture.drag {
                return self.drag(view, scene.layout(), target, phase, x, y);
            }
            self.image_press = None;
            let press = capture.event;
            let hit = pointer_event(view, scene, target, x, y)?;
            let (start_x, start_y) = press.image_position()?;
            let (end_x, end_y) = hit.image_position()?;
            // Pressing a focused window can republish the same image before release.
            if !hit.target.same_window(press.target)
                || hit.element != press.element
                || hit.action != press.action
                || start_x.abs_diff(end_x).max(start_y.abs_diff(end_y)) >= 6
            {
                return None;
            }
            if phase == PointerPhase::Release {
                return Some(Event {
                    kind: IMAGE_RELEASE,
                    ..hit
                });
            }
            self.image_press = Some(capture);
            return None;
        }
        let result = if self.slider.is_some() {
            self.slide(view, scene, target, x, y)
        } else {
            self.scroll(view, scene, target, y)
        };
        if phase == PointerPhase::Release {
            self.cancel();
        }
        result
    }
    fn drag(
        &mut self,
        view: &Document,
        layout: &crate::layout::Layout,
        target: Identity,
        phase: PointerPhase,
        x: i32,
        y: i32,
    ) -> Option<Event> {
        let last = self.image_press?.event;
        // A new recipe can move the image, but cannot transfer an existing
        // capture to another window, action, or non-draggable replacement.
        let index = view.nodes[..view.len as usize].iter().position(|n| {
            n.id == last.element
                && n.action == last.action
                && n.kind == crate::Kind::Icon
                && n.state & crate::state::DRAG_POINTER != 0
        });
        let Some(i) = index.filter(|_| last.target.same_window(target)) else {
            self.cancel();
            return None;
        };
        let placed = &layout.nodes[i];
        let content = placed.bounds.inset(view.insets(layout.style(view, i)));
        let visible = content.intersect(placed.clip);
        if placed.hidden
            || placed.disabled
            || visible.width == 0
            || visible.height == 0
            || layout
                .modal_popup(view)
                .is_some_and(|p| crate::layout::Layout::popup_of(view, i) != Some(p))
        {
            return self.cancel_event(view, target);
        }
        let dx = x.clamp(visible.x, visible.right() - 1).abs_diff(content.x);
        let dy = y.clamp(visible.y, visible.bottom() - 1).abs_diff(content.y);
        if dx >= crate::surface::MAX_EXTENT || dy >= crate::surface::MAX_EXTENT {
            return self.cancel_event(view, target);
        }
        let event = Event {
            target,
            kind: if phase == PointerPhase::Release {
                IMAGE_RELEASE
            } else {
                IMAGE_DRAG
            },
            value: ((dy << 16) | dx) as i32,
            ..last
        };
        self.image_press = None;
        event.validate(target, view).ok()?;
        if event.kind == IMAGE_DRAG {
            self.image_press = Some(ImageCapture { event, drag: true });
            if event.value == last.value {
                return None;
            }
        }
        Some(event)
    }
    fn slide(
        &mut self,
        view: &Document,
        scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
        target: Identity,
        x: i32,
        y: i32,
    ) -> Option<Event> {
        let mut capture = self.slider.take()?;
        if !capture.target.same_window(target) {
            return None;
        }
        let index = view.nodes[..view.len as usize]
            .iter()
            .position(|n| n.id == capture.element)?;
        let event = match (view.nodes[index].kind, capture.kind) {
            (crate::Kind::TextArea, SELECT) => {
                area_event(view, scene, target, index, x, y, SELECT)?
            }
            (crate::Kind::TextArea, SCROLL) => {
                area_horizontal_scroll_event(view, scene, target, index, x)?
            }
            (crate::Kind::TextArea, _) => area_strip_event(view, scene, target, index, y)?,
            _ => slider_event(view, scene, target, index, x)?,
        };
        // Only a changed position is news to the application.
        let changed = event.value != capture.last;
        capture.last = event.value;
        self.slider = Some(capture);
        changed.then_some(event)
    }
    fn scroll(
        &mut self,
        view: &Document,
        scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
        target: Identity,
        y: i32,
    ) -> Option<Event> {
        let capture = self.capture.take()?;
        if !capture.target.same_window(target) {
            return None;
        }
        let index = view.nodes[..view.len as usize]
            .iter()
            .position(|n| n.id == capture.element)?;
        let bar = scene.scrollbar(index)?;
        if bar.track != capture.track
            || bar.track.intersect(scene.scrollbar_clip(index)) != bar.track
        {
            return None;
        }
        let travel = bar.track.height - bar.thumb.height;
        let position = (i64::from(y) - i64::from(bar.track.y) - i64::from(capture.grab))
            .clamp(0, i64::from(travel)) as u64;
        let event = Event {
            target,
            element: capture.element,
            kind: SCROLL,
            action: 0,
            value: (position * u64::from(bar.maximum) / u64::from(travel.max(1))).min(1_048_576)
                as i32,
        };
        event.validate(target, view).ok()?;
        self.capture = Some(capture);
        Some(event)
    }
}

#[derive(Clone, Copy)]
pub enum Key {
    /// A `text_area::edit` value: for a focused text area only, except that
    /// Up and Down also move between the items of an open menu.
    Edit(i32),
    Next,
    Previous,
    Activate,
    PageUp,
    PageDown,
    Character(char),
    Backspace,
    /// Escape: closes the open menu (activates its popup's action). Without one
    /// it presses the control with the action `escape`, for a part of the window
    /// that can be left.
    Cancel,
    /// A platform command resolves to one enabled, visible action in the
    /// presented scope. It does not bypass the ordinary owner event queue.
    Shortcut(u32),
    /// Ctrl with a character that is no platform command. Only an image with
    /// key-input takes it.
    Chord(char),
    /// `keys::Press::Held`. Where no image takes it, Shift+Enter is Enter and the
    /// others mean nothing.
    Held(keys::Named, u8),
}

fn focused(node: &crate::Node) -> bool {
    node.state & crate::state::FOCUSED != 0
}
/// Navigation, hit testing and semantics share the presented layout. Scroll
/// events carry its clamped absolute offset, including after a resize.
pub fn key_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    key: Key,
) -> Option<Event> {
    let key = match key {
        Key::Held(named, modifiers) => {
            let taken = surface_key(view, scene.layout(), target, key);
            if taken.is_some() || (named, modifiers) != (keys::Named::Enter, keys::SHIFT) {
                return taken;
            }
            Key::Activate
        }
        // Without the focus anywhere the keyboard is the picture's.
        Key::Next | Key::Previous if !view.nodes[..view.len as usize].iter().any(focused) => {
            let held = u8::from(matches!(key, Key::Previous)) * keys::SHIFT;
            let tab = Key::Held(keys::Named::Tab, held);
            if let Some(event) = surface_key(view, scene.layout(), target, tab) {
                return Some(event);
            }
            key
        }
        _ => key,
    };
    control_key(view, scene, target, key)
        .or_else(|| surface_key(view, scene.layout(), target, key))
        .or_else(|| matches!(key, Key::Cancel).then(|| written(view, target, edit::ESCAPE))?)
}
/// `key` for the text area that is being written in.
fn written(view: &Document, target: Identity, key: i32) -> Option<Event> {
    let area = view.nodes[..view.len as usize]
        .iter()
        .find(|n| n.kind == crate::Kind::TextArea && n.state & crate::state::FOCUSED != 0)?;
    let event = Event {
        target,
        element: area.id,
        kind: EDIT,
        value: key,
        action: 0,
    };
    event.validate(target, view).ok()?;
    Some(event)
}
/// The one visible image with key-input takes what the controls left over.
/// An open menu or dialog keeps the whole keyboard, a text field its typing.
fn surface_key(
    view: &Document,
    layout: &crate::layout::Layout,
    target: Identity,
    key: Key,
) -> Option<Event> {
    use keys::Press;
    let press = match key {
        Key::Character(c) => Press::Character(c),
        Key::Chord(c) => Press::Chord(c),
        Key::Edit(value) => Press::Edit(value),
        Key::Shortcut(action) => Press::Command(
            COMMANDS
                .iter()
                .position(|name| crate::symbol(name) == action)? as u8,
        ),
        Key::Activate => Press::Enter,
        Key::Cancel => Press::Escape,
        Key::Backspace => Press::Backspace,
        Key::PageUp => Press::PageUp,
        Key::PageDown => Press::PageDown,
        Key::Held(named, modifiers) => Press::Held(named, modifiers),
        Key::Next | Key::Previous => return None,
    };
    let nodes = &view.nodes[..view.len as usize];
    let typing = nodes.iter().any(|n| {
        n.state & crate::state::FOCUSED != 0
            && matches!(n.kind, crate::Kind::TextInput | crate::Kind::TextArea)
    });
    // Commands and chords mean the document even while its name is edited.
    if typing && !matches!(key, Key::Chord(_) | Key::Shortcut(_) | Key::Held(..))
        || layout.modal_popup(view).is_some()
    {
        return None;
    }
    let mut surfaces = nodes.iter().enumerate().filter(|(i, n)| {
        let placed = &layout.nodes[*i];
        let visible = placed.bounds.intersect(placed.clip);
        n.state & crate::state::KEY_INPUT != 0
            && !placed.hidden
            && !placed.disabled
            && visible.width != 0
            && visible.height != 0
    });
    let (_, node) = surfaces.next()?;
    let held = matches!(key, Key::Held(..));
    if surfaces.next().is_some() || held && node.wants & crate::wants::HELD_KEYS == 0 {
        return None;
    }
    let event = Event {
        target,
        element: node.id,
        kind: KEY,
        value: press.encode(),
        action: node.action,
    };
    event.validate(target, view).ok()?;
    Some(event)
}
/// The one that a command of the keyboard is for: the visible control with that
/// action, or else a menu item in a closed menu.
fn recipient(
    view: &Document,
    layout: &crate::layout::Layout,
    modal: Option<usize>,
    action: u32,
) -> Option<(u32, u32)> {
    let mut candidates = view.nodes[..view.len as usize]
        .iter()
        .enumerate()
        .filter(|(i, node)| {
            let placed = &layout.nodes[*i];
            let visible = placed.bounds.intersect(placed.clip);
            node.action == action
                && !placed.hidden
                && !placed.disabled
                && visible.width != 0
                && visible.height != 0
                && modal.is_none_or(|m| crate::layout::Layout::held(view, m, *i))
        });
    if let Some((_, node)) = candidates.next() {
        // Ambiguous commands must not select an arbitrary recipient.
        return candidates.next().is_none().then_some((node.id, ACTIVATE));
    }
    // A menu item in a closed menu keeps its accelerator. An open menu or
    // dialog holds the keyboard, as it holds the pointer.
    if modal.is_some() {
        return None;
    }
    let mut items = (0..view.len as usize)
        .filter(|i| view.nodes[*i].action == action && in_closed_menu(view, *i));
    let index = items.next()?;
    items
        .next()
        .is_none()
        .then_some((view.nodes[index].id, COMMAND))
}
fn control_key(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    key: Key,
) -> Option<Event> {
    let layout = scene.layout();
    let modal = layout.modal_popup(view);
    let focused = view.nodes[..view.len as usize]
        .iter()
        .position(|n| n.state & crate::state::FOCUSED != 0)
        .filter(|i| modal.is_none_or(|m| crate::layout::Layout::held(view, m, *i)));
    let mut event = Event {
        target,
        ..Event::EMPTY
    };
    // The text that is being written comes before a control or a menu entry for
    // something else in the window.
    let typing = focused.filter(|i| {
        matches!(
            view.nodes[*i].kind,
            crate::Kind::TextInput | crate::Kind::TextArea
        )
    });
    match key {
        Key::Chord(_) | Key::Held(..) => return None,
        Key::Shortcut(action) => {
            if action == 0 {
                return None;
            }
            if let (Some(index), Some(key)) = (typing, edit::clipboard(action)) {
                event.element = view.nodes[index].id;
                event.kind = if view.nodes[index].kind == crate::Kind::TextArea {
                    EDIT
                } else {
                    FIELD
                };
                event.value = key;
                event.validate(target, view).ok()?;
                return Some(event);
            }
            (event.element, event.kind) = recipient(view, layout, modal, action)?;
            event.action = action;
        }
        Key::Edit(value) => {
            let area = focused.filter(|i| view.nodes[*i].kind == crate::Kind::TextArea);
            if let Some(index) = area {
                event.element = view.nodes[index].id;
                event.kind = EDIT;
                event.value = value;
            } else {
                // The arrows of an open menu go to the menu, which knows its
                // levels; in any other popup they move the focus.
                if let Some(menu) = modal.filter(|m| crate::layout::Layout::is_menu(view, *m)) {
                    event.element = view.nodes[menu].id;
                    event.kind = EDIT;
                    event.value = value;
                    event.validate(target, view).ok()?;
                    return Some(event);
                }
                if modal.is_none() {
                    let action = match value {
                        edit::SELECT_ALL => crate::symbol("select-all"),
                        edit::DELETE => crate::symbol("delete-selection"),
                        _ => return None,
                    };
                    if typing.is_some() {
                        return None;
                    }
                    (event.element, event.kind) = recipient(view, layout, None, action)?;
                    event.action = action;
                    event.validate(target, view).ok()?;
                    return Some(event);
                }
                let key = edit::key(value);
                if !matches!(key, edit::UP | edit::DOWN) {
                    return None;
                }
                let index = layout.focus_next(view, focused, key == edit::UP)?;
                event.element = view.nodes[index].id;
                event.kind = FOCUS;
            }
        }
        Key::Activate | Key::Next | Key::PageUp | Key::PageDown
            if focused.is_some_and(|i| view.nodes[i].kind == crate::Kind::TextArea) =>
        {
            event.element = view.nodes[focused?].id;
            event.kind = EDIT;
            event.value = match key {
                Key::Activate => edit::NEWLINE,
                Key::Next => edit::TAB,
                Key::PageUp => edit::PAGE_UP,
                _ => edit::PAGE_DOWN,
            };
        }
        Key::Next | Key::Previous => {
            let index = layout.focus_next(view, focused, matches!(key, Key::Previous))?;
            event.element = view.nodes[index].id;
            event.kind = FOCUS;
            if view.nodes[index].kind == crate::Kind::Tooltip {
                event.action = crate::tooltip::ACTION;
            }
        }
        Key::Character(c)
            if c != ' '
                || focused.is_some_and(|i| {
                    matches!(
                        view.nodes[i].kind,
                        crate::Kind::TextInput | crate::Kind::TextArea
                    )
                }) =>
        {
            event.element = view.nodes[focused?].id;
            event.kind = TEXT;
            event.value = c as i32;
        }
        Key::Backspace => {
            event.element = view.nodes[focused?].id;
            event.kind = ERASE;
        }
        Key::Cancel => {
            if let Some(n) = view.nodes[..view.len as usize]
                .iter()
                .find(|n| n.kind == crate::Kind::Tooltip && n.state & crate::state::SELECTED != 0)
            {
                event.element = n.id;
                event.kind = HOVER;
                event.validate(target, view).ok()?;
                return Some(event);
            }
            let Some(index) = layout.modal_popup(view) else {
                let action = crate::symbol("escape");
                (event.element, event.kind) = recipient(view, layout, None, action)?;
                event.action = action;
                event.validate(target, view).ok()?;
                return Some(event);
            };
            event.element = view.nodes[index].id;
            event.kind = ACTIVATE;
            event.action = view.nodes[index].action;
        }
        Key::Activate | Key::Character(_) => {
            let index = focused?;
            let placed = &layout.nodes[index];
            if placed.hidden || placed.disabled || placed.clip.width == 0 || placed.clip.height == 0
            {
                return None;
            }
            event.element = view.nodes[index].id;
            event.kind = ACTIVATE;
            event.action = view.nodes[index].action;
        }
        Key::PageUp | Key::PageDown => {
            if modal.is_some() {
                return None;
            }
            let scrollable = |i: &usize| {
                layout.style(view, *i).overflow == 2
                    && !layout.nodes[*i].hidden
                    && !layout.nodes[*i].disabled
                    && layout.nodes[*i].clip.width != 0
                    && layout.nodes[*i].clip.height != 0
                    && scene.scrollbar(*i).is_some()
            };
            // Prefer the focused item's nearest scroll owner. Without one,
            // start with an inner viewport, not an unrelated outer panel.
            let mut ancestor = focused;
            let mut owner = None;
            while let Some(i) = ancestor {
                if scrollable(&i) {
                    owner = Some(i);
                    break;
                }
                ancestor =
                    (view.nodes[i].parent != crate::NONE).then_some(view.nodes[i].parent as usize);
            }
            let index = owner.or_else(|| (0..layout.len).rev().find(scrollable))?;
            let placed = &layout.nodes[index];
            let max = scene.scrollbar(index)?.maximum;
            let step = placed.bounds.height.max(1);
            event.element = view.nodes[index].id;
            event.kind = SCROLL;
            event.value = if matches!(key, Key::PageUp) {
                placed.scroll_y.saturating_sub(step)
            } else {
                placed.scroll_y.saturating_add(step).min(max)
            }
            .min(1_048_576) as i32;
        }
    }
    event.validate(target, view).ok()?;
    Some(event)
}
/// A track press moves the thumb center to the pointer. No application ID or
/// metric-specific hit coordinates are interpreted by the host.
pub fn pointer_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    x: i32,
    y: i32,
) -> Option<Event> {
    let menu = menu_holds(view, scene, x, y);
    for i in (0..view.len as usize).rev().filter(|_| !menu) {
        if let Some(bar) = scene.scrollbar(i) {
            if bar.track.intersect(scene.scrollbar_clip(i)).contains(x, y) {
                let travel = bar.track.height - bar.thumb.height;
                let position = (y - bar.track.y - bar.thumb.height as i32 / 2).max(0) as u32;
                let value = (u64::from(position.min(travel)) * u64::from(bar.maximum)
                    / u64::from(travel.max(1)))
                .min(1_048_576) as i32;
                let event = Event {
                    target,
                    element: view.nodes[i].id,
                    kind: SCROLL,
                    value,
                    action: 0,
                };
                event.validate(target, view).ok()?;
                return Some(event);
            }
        }
    }
    let element = scene.hit(x, y)?;
    let index = view.nodes[..view.len as usize]
        .iter()
        .position(|n| n.id == element)?;
    if view.nodes[index].kind == crate::Kind::Icon {
        let layout = scene.layout();
        let content = layout.nodes[index]
            .bounds
            .inset(view.insets(layout.style(view, index)));
        if !content.contains(x, y) {
            return None;
        }
        let dx = x.checked_sub(content.x)?;
        let dy = y.checked_sub(content.y)?;
        if dx as u32 >= crate::surface::MAX_EXTENT || dy as u32 >= crate::surface::MAX_EXTENT {
            return None;
        }
        let event = Event {
            target,
            element,
            kind: IMAGE_PRESS,
            value: (dy << 16) | dx,
            action: view.nodes[index].action,
        };
        event.validate(target, view).ok()?;
        return Some(event);
    }
    if view.nodes[index].kind == crate::Kind::Slider {
        return slider_event(view, scene, target, index, x);
    }
    if view.nodes[index].kind == crate::Kind::TextArea {
        return area_strip_event(view, scene, target, index, y)
            .filter(|_| area_strip_holds(view, scene, index, x, y))
            .or_else(|| {
                area_horizontal_scroll_event(view, scene, target, index, x)
                    .filter(|_| area_horizontal_scrollbar_contains(view, scene, index, x, y))
            })
            .or_else(|| area_event(view, scene, target, index, x, y, CARET));
    }
    // A pointer press enters a text field; only keyboard activation submits
    // its action. Sharing activation here made rename/search fields submit
    // as soon as the user clicked them to edit.
    if view.nodes[..view.len as usize]
        .iter()
        .any(|n| n.id == element && n.kind == crate::Kind::TextInput)
    {
        let event = Event {
            target,
            element,
            kind: FOCUS,
            action: 0,
            value: 0,
        };
        event.validate(target, view).ok()?;
        return Some(event);
    }
    activation(view, target, element)
}
/// The value under `x` on slider `index`, from the geometry it is drawn with.
fn slider_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    index: usize,
    x: i32,
) -> Option<Event> {
    let layout = scene.layout();
    let placed = &layout.nodes[index];
    if view.nodes[index].kind != crate::Kind::Slider || placed.hidden || placed.disabled {
        return None;
    }
    let content = placed.bounds.inset(view.insets(layout.style(view, index)));
    let geometry = crate::slider::geometry(content)?;
    let event = Event {
        target,
        element: view.nodes[index].id,
        kind: VALUE,
        value: i32::from(geometry.value(x)),
        action: view.nodes[index].action,
    };
    event.validate(target, view).ok()?;
    Some(event)
}
/// The content box of text area `index` and its strip geometry, while enabled.
fn area_geometry(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    index: usize,
) -> Option<(crate::text_area::Geometry, u16)> {
    let layout = scene.layout();
    let placed = &layout.nodes[index];
    let node = &view.nodes[index];
    if node.kind != crate::Kind::TextArea || placed.hidden || placed.disabled {
        return None;
    }
    let style = layout.style(view, index);
    let content = placed.bounds.inset(view.insets(style));
    Some((
        crate::text_area::geometry_with_scroll(content, node.value, node.scroll_x),
        style.font_size,
    ))
}
/// Whether a press there moves the text of an area instead of its caret.
pub fn over_area_scrollbar(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    index: usize,
    x: i32,
    y: i32,
) -> bool {
    area_strip_holds(view, scene, index, x, y)
        || area_horizontal_scrollbar_contains(view, scene, index, x, y)
}
fn area_horizontal_scrollbar_contains(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    index: usize,
    x: i32,
    y: i32,
) -> bool {
    area_geometry(view, scene, index)
        .and_then(|(g, _)| g.horizontal_track)
        .is_some_and(|side| {
            Rect {
                y: side.y - 2,
                height: side.height + 2,
                ..side
            }
            .contains(x, y)
        })
}
/// The horizontal scrollbar's value under `x`: a VALUE event at
/// `text_area::HORIZONTAL_SCROLL_EVENT_BASE` plus the position, with the area's action.
fn area_horizontal_scroll_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    index: usize,
    x: i32,
) -> Option<Event> {
    let (g, _) = area_geometry(view, scene, index)?;
    let event = Event {
        target,
        element: view.nodes[index].id,
        kind: VALUE,
        value: crate::text_area::HORIZONTAL_SCROLL_EVENT_BASE
            + i32::from(g.horizontal_position(x)?),
        action: view.nodes[index].action,
    };
    event.validate(target, view).ok()?;
    Some(event)
}
fn area_strip_holds(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    index: usize,
    x: i32,
    y: i32,
) -> bool {
    area_geometry(view, scene, index)
        .and_then(|(g, _)| g.track)
        .is_some_and(|track| {
            Rect {
                x: track.x - 2,
                width: track.width + 2,
                ..track
            }
            .contains(x, y)
        })
}
/// The offset under the pointer, clamped to the area's lines. For an area with
/// `drag-pointer` its place in the text box: nobody else knows those letters.
fn area_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    index: usize,
    x: i32,
    y: i32,
    kind: u32,
) -> Option<Event> {
    let (g, size) = area_geometry(view, scene, index)?;
    let (x, y) = (x - g.text.x, y - g.text.y);
    let value = if view.nodes[index].state & crate::state::DRAG_POINTER != 0 {
        let within = |at: i32, size: u32| at.clamp(0, size.saturating_sub(1) as i32);
        within(y, g.text.height) << 16 | within(x, g.text.width)
    } else {
        crate::text_area::offset_at(view.text_of(index), size, x, y) as i32
    };
    let event = Event {
        target,
        element: view.nodes[index].id,
        kind,
        value,
        action: 0,
    };
    event.validate(target, view).ok()?;
    Some(event)
}
/// The position strip's value under `y`: a VALUE event with the area's action.
fn area_strip_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    index: usize,
    y: i32,
) -> Option<Event> {
    let (g, _) = area_geometry(view, scene, index)?;
    let event = Event {
        target,
        element: view.nodes[index].id,
        kind: VALUE,
        value: i32::from(g.position(y)?),
        action: view.nodes[index].action,
    };
    event.validate(target, view).ok()?;
    Some(event)
}
/// Whether item `index` sits in a closed menu: enabled and not hidden itself,
/// with every hidden ancestor a popup, at least one, and none disabled.
/// Rows of a virtual list are data, never menu items.
fn in_closed_menu(view: &Document, index: usize) -> bool {
    let node = &view.nodes[index];
    if node.action == 0
        || node.state & (crate::state::HIDDEN | crate::state::DISABLED) != 0
        || !crate::catalog::actionable(node.kind)
        || crate::virtual_list::in_template(view, index)
    {
        return false;
    }
    let mut closed = false;
    let mut current = node.parent;
    let mut depth = 0;
    while current != crate::NONE {
        depth += 1;
        if depth > crate::MAX_DEPTH || usize::from(current) >= usize::from(view.len) {
            return false;
        }
        let ancestor = &view.nodes[usize::from(current)];
        if ancestor.state & crate::state::DISABLED != 0 {
            return false;
        }
        if ancestor.state & crate::state::HIDDEN != 0 {
            if ancestor.kind != crate::Kind::Popup {
                return false;
            }
            closed = true;
        }
        current = ancestor.parent;
    }
    closed
}
/// Whether an open popup decides this press: the point is on one, or a menu
/// with a dismiss action is open (then a press elsewhere only closes it).
fn menu_holds(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    x: i32,
    y: i32,
) -> bool {
    let layout = scene.layout();
    layout.over_popup(view, x, y) || layout.modal_popup(view).is_some()
}
fn activation(view: &Document, target: Identity, element: u32) -> Option<Event> {
    let node = view.nodes[..view.len as usize]
        .iter()
        .find(|n| n.id == element)?;
    let event = Event::activation(Action {
        target,
        element,
        action: node.action,
    });
    event.validate(target, view).ok()?;
    Some(event)
}
/// The element under a secondary (context) click, ignoring open popups: a
/// second right-click on another item moves the menu there, as on a desktop.
pub fn context_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    x: i32,
    y: i32,
) -> Option<Event> {
    let index = scene.layout().hit_beneath(view, x, y)?;
    activation(view, target, view.nodes[index].id)
}
/// What the secondary button does at (x, y): `CONTEXT` for the element with
/// `context-menu` there, also beside an open menu, which the program replaces.
/// Anywhere else it closes an open menu.
pub fn secondary_event(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    x: i32,
    y: i32,
) -> Option<Event> {
    use crate::layout::Layout;
    let layout = scene.layout();
    // A panel or a dialog keeps the pointer to itself.
    let kept = |popup| !Layout::is_menu(view, popup);
    if layout.over_popup(view, x, y) || layout.modal_popup(view).is_some_and(kept) {
        return None;
    }
    context_place(view, scene, target, x, y).or_else(|| popup_dismiss(view, scene, target))
}
fn context_place(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
    x: i32,
    y: i32,
) -> Option<Event> {
    let layout = scene.layout();
    let index = (0..view.len as usize).rev().find(|i| {
        let placed = &layout.nodes[*i];
        view.nodes[*i].wants & crate::wants::CONTEXT != 0
            && !placed.hidden
            && !placed.disabled
            && placed.clip.contains(x, y)
    })?;
    let node = &view.nodes[index];
    let content = match area_geometry(view, scene, index) {
        Some((area, _)) => area.text,
        None => layout.nodes[index]
            .bounds
            .inset(view.insets(layout.style(view, index))),
    };
    let within =
        |at: i32, size: u32| at.clamp(0, size.clamp(1, crate::surface::MAX_EXTENT) as i32 - 1);
    let event = Event {
        target,
        element: node.id,
        kind: CONTEXT,
        value: within(y - content.y, content.height) << 16 | within(x - content.x, content.width),
        action: node.action,
    };
    event.validate(target, view).ok()?;
    Some(event)
}
/// Close the open menu or popup: its action, as a press outside it would send.
/// None when no popup with an action is open.
pub fn popup_dismiss(
    view: &Document,
    scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
    target: Identity,
) -> Option<Event> {
    let layout = scene.layout();
    let modal = layout.modal_popup(view)?;
    let index = (0..modal)
        .filter(|_| crate::layout::Layout::is_menu(view, modal))
        .find(|i| layout.is_open(view, *i) && crate::layout::Layout::is_menu(view, *i))
        .unwrap_or(modal);
    activation(view, target, view.nodes[index].id)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub target: Identity,
    pub element: u32,
    pub kind: u32,
    pub value: i32,
    pub action: u32,
}
impl Event {
    pub const EMPTY: Self = Self {
        target: Action::EMPTY.target,
        element: 0,
        kind: 0,
        value: 0,
        action: 0,
    };
    pub fn activation(a: Action) -> Self {
        Self {
            target: a.target,
            element: a.element,
            kind: ACTIVATE,
            value: 0,
            action: a.action,
        }
    }
    pub fn image_position(self) -> Option<(u32, u32)> {
        // Positions take twelve bits each. Modifiers use three spare ones.
        let x = self.value as u32 & 0xffff & !MODIFIER_BITS;
        let y = self.value as u32 >> 16;
        (self.positioned() && x < crate::surface::MAX_EXTENT && y < crate::surface::MAX_EXTENT)
            .then_some((x, y))
    }
    /// The place in the text box that a CARET or SELECT event of an area with
    /// `drag-pointer` names, for [`crate::text_area::Frame::source_at`].
    pub fn area_place(self) -> Option<(u32, u32)> {
        let (x, y) = (self.value as u32 & 0xffff, self.value as u32 >> 16);
        (matches!(self.kind, CARET | SELECT)
            && x < crate::surface::MAX_EXTENT
            && y < crate::surface::MAX_EXTENT)
            .then_some((x, y))
    }
    fn positioned(self) -> bool {
        matches!(
            self.kind,
            IMAGE_PRESS | IMAGE_RELEASE | IMAGE_ENTER | IMAGE_MOVE | IMAGE_DRAG | CONTEXT
        )
    }
    /// `keys::SHIFT`, `CONTROL` and `ALT` held during this pointer event.
    /// Always zero for an image without key-input.
    pub fn modifiers(self) -> u8 {
        if self.positioned() {
            ((self.value as u32 & MODIFIER_BITS) >> MODIFIER_SHIFT) as u8
        } else {
            0
        }
    }
    /// The host adds the modifiers for every image of a view that takes keys,
    /// so a list drawn beside the main image knows about Ctrl and Shift too.
    pub fn with_modifiers(self, view: &Document, modifiers: u8) -> Self {
        let wanted = self.positioned()
            && view.nodes[..view.len as usize]
                .iter()
                .any(|n| n.state & crate::state::KEY_INPUT != 0);
        if !wanted {
            return self;
        }
        let bits = (u32::from(modifiers) << MODIFIER_SHIFT) & MODIFIER_BITS;
        Self {
            value: (self.value as u32 & !MODIFIER_BITS | bits) as i32,
            ..self
        }
    }
    /// Which of `edit::CUT`, `COPY` and `PASTE` of `text_area` the person asks for
    /// here, with a key or on a control. It lets the program of the window use
    /// the clipboard once.
    pub fn clipboard(self) -> Option<i32> {
        match self.kind {
            ACTIVATE | COMMAND => match keys::Press::clipboard(self.action)? {
                keys::Press::COPY_SPECIAL => Some(edit::COPY),
                keys::Press::PASTE_SPECIAL => Some(edit::PASTE),
                _ => edit::clipboard(self.action),
            },
            EDIT | FIELD => Some(self.value).filter(|v| (edit::CUT..=edit::PASTE).contains(v)),
            KEY => match keys::Press::decode(self.value)? {
                keys::Press::COPY_SPECIAL => Some(edit::COPY),
                keys::Press::PASTE_SPECIAL => Some(edit::PASTE),
                keys::Press::Command(index) => {
                    edit::clipboard(crate::symbol(COMMANDS[usize::from(index)]))
                }
                _ => None,
            },
            _ => None,
        }
    }
    /// The same owner, window and incarnation, and the presented revision.
    fn identity_matches(target: Identity, identity: Identity) -> Result<(), Error> {
        if identity.owner == 0
            || identity.window == 0
            || identity.incarnation == 0
            || (target.owner, target.window, target.incarnation)
                != (identity.owner, identity.window, identity.incarnation)
        {
            return Err(Error::Owner);
        }
        if identity.epoch == 0
            || target.epoch != identity.epoch
            || identity.revision == 0
            || target.revision != identity.revision
        {
            return Err(Error::Stale);
        }
        Ok(())
    }
    pub fn validate(self, identity: Identity, view: &Document) -> Result<(), Error> {
        if self.kind == ACTIVATE {
            if self.value != 0 {
                return Err(Error::Value);
            }
            return Action {
                target: self.target,
                element: self.element,
                action: self.action,
            }
            .validate(identity, view);
        }
        view.validate()?;
        if self.kind == COMMAND {
            Self::identity_matches(self.target, identity)?;
            let index = view.nodes[..view.len as usize]
                .iter()
                .position(|n| n.id == self.element)
                .ok_or(Error::Stale)?;
            return if self.value == 0
                && self.action != 0
                && view.nodes[index].action == self.action
                && in_closed_menu(view, index)
            {
                Ok(())
            } else {
                Err(Error::Value)
            };
        }
        Self::identity_matches(self.target, identity)?;
        let index = view.nodes[..view.len as usize]
            .iter()
            .position(|n| n.id == self.element)
            .ok_or(Error::Stale)?;
        let node = &view.nodes[index];
        let action = if matches!(
            self.kind,
            VALUE
                | IMAGE_PRESS
                | IMAGE_RELEASE
                | IMAGE_ENTER
                | IMAGE_MOVE
                | IMAGE_LEAVE
                | IMAGE_DRAG
                | IMAGE_CANCEL
                | KEY
                | CONTEXT
        ) || (self.kind == FOCUS && node.kind == crate::Kind::Tooltip)
        {
            node.action
        } else {
            0
        };
        let text_field = matches!(node.kind, crate::Kind::TextInput | crate::Kind::TextArea);
        let focused = node.state & crate::state::FOCUSED != 0;
        let area_offset = |value: i32| {
            if node.kind != crate::Kind::TextArea {
                return false;
            }
            if node.state & crate::state::DRAG_POINTER != 0 {
                return self.area_place().is_some();
            }
            usize::try_from(value).is_ok_and(|at| {
                let text = view.text_of(index);
                at <= text.len() && text.is_char_boundary(at)
            })
        };
        let keyed = || {
            let nodes = &view.nodes[..view.len as usize];
            nodes.iter().any(|n| n.state & crate::state::KEY_INPUT != 0)
        };
        if self.action != action || self.modifiers() != 0 && !keyed() {
            return Err(Error::Value);
        }
        match self.kind {
            KEY if node.state & crate::state::KEY_INPUT != 0
                && keys::Press::decode(self.value).is_some_and(|press| {
                    let held = matches!(press, keys::Press::Held(..));
                    !held || node.wants & crate::wants::HELD_KEYS != 0
                }) => {}
            CONTEXT
                if node.wants & crate::wants::CONTEXT != 0 && self.image_position().is_some() => {}
            IMAGE_ENTER | IMAGE_MOVE
                if node.state & crate::state::TRACK_POINTER != 0
                    && self.image_position().is_some() => {}
            IMAGE_LEAVE if node.state & crate::state::TRACK_POINTER != 0 && self.value == 0 => {}
            IMAGE_DRAG
                if node.kind == crate::Kind::Icon
                    && node.state & crate::state::DRAG_POINTER != 0
                    && self.image_position().is_some() => {}
            IMAGE_CANCEL
                if node.kind == crate::Kind::Icon
                    && node.state & crate::state::DRAG_POINTER != 0
                    && self.value == 0 => {}
            IMAGE_PRESS | IMAGE_RELEASE
                if node.kind == crate::Kind::Icon
                    && node.action != 0
                    && self.image_position().is_some() => {}
            TEXT if text_field
                && focused
                && char::from_u32(self.value as u32).is_some_and(|c| !c.is_control()) => {}
            ERASE if text_field && focused && self.value == 0 => {}
            CARET | SELECT if area_offset(self.value) => {}
            EDIT if node.kind == crate::Kind::TextArea && focused && edit::valid(self.value) => {}
            FIELD
                if node.kind == crate::Kind::TextInput && focused && self.clipboard().is_some() => {
            }
            VALUE
                if node.kind == crate::Kind::TextArea
                    && node.action != 0
                    && node.value <= 10000
                    && (0..=10000).contains(&self.value) => {}
            VALUE
                if node.kind == crate::Kind::TextArea
                    && node.action != 0
                    && crate::text_area::decode_horizontal_scroll(node.scroll_x).is_some()
                    && crate::text_area::horizontal_scroll_event_position(self.value).is_some() => {
            }
            FOCUS if node.action != 0 && self.value == 0 => {}
            HOVER if node.kind == crate::Kind::Tooltip && (0..=1).contains(&self.value) => {}
            // That the pointer stays somewhere is for the runtime to say.
            POINT
                if (node.kind == crate::Kind::MenuItem || node.role == crate::Role::MenuTitle)
                    && (0..=1).contains(&self.value) => {}
            EDIT if crate::layout::Layout::is_menu(view, index) && edit::valid(self.value) => {}
            VALUE
                if node.kind == crate::Kind::Slider
                    && node.action != 0
                    && (0..=10000).contains(&self.value) => {}
            SCROLL
                if (view.resolved_style(index, u32::MAX).overflow == 2
                    || view.resolved_style(index, 0).overflow == 2)
                    && (0..=1_048_576).contains(&self.value) => {}
            _ => return Err(Error::Value),
        }
        let mut current = node;
        loop {
            if current.state & (crate::state::DISABLED | crate::state::HIDDEN) != 0 {
                return Err(Error::Disabled);
            }
            if current.parent == crate::NONE {
                break;
            }
            current = &view.nodes[current.parent as usize];
        }
        Ok(())
    }
}
const _: () = assert!(core::mem::size_of::<Event>() == 56);
const MODIFIER_SHIFT: u32 = 12;
const MODIFIER_BITS: u32 = 0x7000;
const _: () = assert!(crate::surface::MAX_EXTENT == 1 << MODIFIER_SHIFT);

/// Passive image tracking is separate from press capture and tooltip focus.
/// Store the last *admitted* hit so a full queue cannot lose a transition.
pub struct ImageHover(Option<Event>);
impl ImageHover {
    pub const EMPTY: Self = Self(None);
    pub fn enabled(view: &Document) -> bool {
        view.nodes[..view.len as usize]
            .iter()
            .any(|n| n.state & crate::state::TRACK_POINTER != 0)
    }
    pub fn leave(
        &mut self,
        view: &Document,
        target: Identity,
        queue: &mut Queue,
    ) -> Result<(), Error> {
        if let Some(old) = self.0 {
            let event = Event {
                target,
                kind: IMAGE_LEAVE,
                value: 0,
                ..old
            };
            // A removed/disabled image or a new window cannot receive stale input.
            if old.target.same_window(target) && event.validate(target, view).is_ok() {
                queue.push_event(event, target, view)?;
            }
            self.0 = None;
        }
        Ok(())
    }
    pub fn motion(
        &mut self,
        view: &Document,
        scene: &crate::paint::Scene<'_, impl AsRef<crate::layout::Layout>>,
        target: Identity,
        x: i32,
        y: i32,
        queue: &mut Queue,
    ) -> Result<(), Error> {
        let next = pointer_event(view, scene, target, x, y).filter(|e| {
            e.kind == IMAGE_PRESS
                && view.nodes[..view.len as usize]
                    .iter()
                    .any(|n| n.id == e.element && n.state & crate::state::TRACK_POINTER != 0)
        });
        let Some(mut event) = next else {
            return self.leave(view, target, queue);
        };
        if let Some(old) = self.0.filter(|e| {
            e.target.same_window(target) && e.element == event.element && e.action == event.action
        }) {
            if old.value == event.value {
                return Ok(());
            }
            event.kind = IMAGE_MOVE;
        } else {
            self.leave(view, target, queue)?;
            event.kind = IMAGE_ENTER;
        }
        queue.push_event(event, target, view)?;
        self.0 = Some(event);
        Ok(())
    }
}

pub struct Queue {
    events: [Event; CAPACITY],
    start: usize,
    len: usize,
}
impl Queue {
    pub const EMPTY: Self = Self {
        events: [Event::EMPTY; CAPACITY],
        start: 0,
        len: 0,
    };
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// Absolute scroll offsets and slider positions coalesce only with the
    /// same trailing event kind for the same element and target.
    /// Leave space after admitting a drag press. At capacity, only a final
    /// release/cancel can supersede its own trailing motion, never an action.
    pub fn push_event(
        &mut self,
        event: Event,
        presented: Identity,
        view: &Document,
    ) -> Result<(), Error> {
        event.validate(presented, view)?;
        if self.len + 1 == CAPACITY
            && event.kind == IMAGE_PRESS
            && view.nodes[..view.len as usize]
                .iter()
                .any(|n| n.id == event.element && n.state & crate::state::DRAG_POINTER != 0)
        {
            return Err(Error::Limit);
        }
        if self.len != 0
            && matches!(
                event.kind,
                SCROLL | VALUE | HOVER | POINT | SELECT | IMAGE_MOVE | IMAGE_DRAG
            )
        {
            let last = &mut self.events[(self.start + self.len - 1) % CAPACITY];
            if last.kind == event.kind
                && last.target == event.target
                && (last.element == event.element || matches!(event.kind, HOVER | POINT))
                && (event.kind != IMAGE_DRAG || last.action == event.action)
            {
                *last = event;
                return Ok(());
            }
        }
        if self.len == CAPACITY {
            let last = &mut self.events[(self.start + self.len - 1) % CAPACITY];
            if matches!(event.kind, IMAGE_RELEASE | IMAGE_CANCEL)
                && last.kind == IMAGE_DRAG
                && last.target == event.target
                && last.element == event.element
                && last.action == event.action
            {
                *last = event;
                return Ok(());
            }
            return Err(Error::Limit);
        }
        self.events[(self.start + self.len) % CAPACITY] = event;
        self.len += 1;
        Ok(())
    }
    /// Revalidate against the exact retained source, never reinterpret an old
    /// element ID in a replacement document. Hosts may retain the preceding
    /// presented recipe while its already admitted input drains.
    pub fn take_event(&mut self, sources: &[(Identity, &Document)]) -> Option<Event> {
        self.deliver_event(sources, |_| true)
    }
    /// A failed publication retains the first valid event for retry. Invalid
    /// stale events are discarded; the callback must not reenter this queue.
    pub fn deliver_event(
        &mut self,
        sources: &[(Identity, &Document)],
        publish: impl FnOnce(&Event) -> bool,
    ) -> Option<Event> {
        while self.len != 0 {
            let event = self.events[self.start];
            let valid = sources
                .iter()
                .any(|(identity, view)| event.validate(*identity, view).is_ok());
            if valid {
                if !publish(&event) {
                    return None;
                }
                self.events[self.start] = Event::EMPTY;
                self.start = (self.start + 1) % CAPACITY;
                self.len -= 1;
                return Some(event);
            }
            self.events[self.start] = Event::EMPTY;
            self.start = (self.start + 1) % CAPACITY;
            self.len -= 1;
        }
        None
    }
    pub fn clear(&mut self) {
        *self = Self::EMPTY;
    }
}
