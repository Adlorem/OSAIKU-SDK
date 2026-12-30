//! What the runtime does with an event beside handing it to the application:
//! help after a rest of the pointer, submenus that open by themselves, and
//! pasting, copying and cutting in fields of one line.
use super::WindowApplication;
use osaiku_ui::{
    input::{Event, ACTIVATE, FIELD, FOCUS, HOVER},
    menu, tooltip, Identity,
};

/// The longest text that is pasted into a field of one line.
pub const PASTE_BYTES: usize = 4096;

/// Shared by the window loop and by whoever runs an application without one,
/// such as `osaiku-testkit`. `now` is the monotonic clock, if it can be read.
pub struct Attention {
    pub tooltip: tooltip::State,
    rest: menu::Rest,
}
impl Attention {
    pub const EMPTY: Self = Self {
        tooltip: tooltip::State::EMPTY,
        rest: menu::Rest::EMPTY,
    };
    /// An event of an accepted frame. True when the window has to be drawn again.
    /// `paste` is empty room for the text that a field takes over.
    pub fn event(
        &mut self,
        app: &mut impl WindowApplication,
        event: Event,
        now: Option<u64>,
        paste: &mut [u8; PASTE_BYTES],
    ) -> bool {
        let mut changed = false;
        if app.tooltips() {
            changed |= match now {
                Some(now) => self.tooltip.event(&event, now),
                None => self.tooltip.cancel(),
            };
        }
        match now {
            Some(now) => self.rest.event(&event, now),
            None => self.rest.cancel(),
        }
        changed
            | match event.kind {
                HOVER => false,
                FIELD => field(app, &event, paste),
                // Help activation belongs to the SDK. Preserve keyboard focus in
                // the app without dispatching a business action.
                ACTIVATE if event.action == tooltip::ACTION => app.event(&Event {
                    kind: FOCUS,
                    ..event
                }),
                _ => app.event(&event),
            }
    }
    /// Time has passed. `current` is the last accepted frame.
    pub fn tick(
        &mut self,
        app: &mut impl WindowApplication,
        current: Identity,
        now: Option<u64>,
    ) -> bool {
        let help = app.tooltips()
            && self.tooltip.active()
            && match now {
                Some(now) => self.tooltip.tick(now),
                None => self.tooltip.cancel(),
            };
        // The pointer stays on an entry of an open menu. The view may have been
        // drawn again since the pointer came.
        let rested = now.and_then(|now| self.rest.due(now)).is_some_and(|event| {
            app.event(&Event {
                target: current,
                ..event
            })
        });
        help | rested
    }
    /// When to call `tick` again at the latest, in microseconds from `now`.
    pub fn interval_us(&self, now: u64) -> Option<u64> {
        let help = self.tooltip.active().then(|| self.tooltip.interval_us(now));
        let rest = self.rest.interval_us(now);
        help.flatten().into_iter().chain(rest).min()
    }
}

/// Paste, copy or cut in a field of one line. True when the application changed.
#[inline(never)]
fn field(app: &mut impl WindowApplication, event: &Event, paste: &mut [u8; PASTE_BYTES]) -> bool {
    let done = crate::clipboard::field(event.value, app.field(event.element), paste);
    let changed = done
        .keys(*event)
        .fold(false, |changed, key| changed | app.event(&key));
    for byte in paste.iter_mut() {
        // SAFETY: a byte of the borrowed room. Its text is not to stay behind.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    changed
}
