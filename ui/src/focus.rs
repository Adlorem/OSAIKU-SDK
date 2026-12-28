//! How the focus reached its element. A person who walks through a window with
//! the keyboard has to see where they are; a person who presses with the
//! pointer knows it already. The ring around the element with the focus is
//! therefore drawn after a key alone, in every window alike. A text field keeps
//! it always, because it tells where typing goes.
//!
//! The answer holds for the whole process, like its language. The runtime
//! follows the events it hands out, and [`Document::set_focus`] writes what was
//! last true into the view, so an application does nothing for it.
//!
//! [`Document::set_focus`]: crate::Document::set_focus
use crate::input::{Event, ACTIVATE, FOCUS};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static KEYBOARD: AtomicBool = AtomicBool::new(false);
static AT: AtomicU32 = AtomicU32::new(0);

/// Whether the focus of the views bound from now on has its ring.
pub fn by_keyboard() -> bool {
    KEYBOARD.load(Ordering::Relaxed)
}
/// For a host that sees the keys and presses themselves.
pub fn select(keyboard: bool) {
    KEYBOARD.store(keyboard, Ordering::Relaxed);
}
/// For the runtime, with each event a window receives. Tab moves the focus to
/// an element, and Enter then activates the same one. The pointer activates any
/// other without the focus having been there.
pub fn follow(event: &Event) {
    match event.kind {
        FOCUS => select(true),
        ACTIVATE if AT.load(Ordering::Relaxed) != event.element => select(false),
        ACTIVATE => {}
        _ => return,
    }
    AT.store(event.element, Ordering::Relaxed);
}
