#![cfg(feature = "compiler")]
//! The ring of the focus after a key and after a press. One test in a process
//! of its own: how the focus moved holds for the whole process.
use osaiku_ui::{
    compiler::compile,
    focus,
    input::{Event, ACTIVATE, FOCUS, SCROLL},
    layout::Rect,
    paint::{Painter, Scene},
    state, symbol, text_model, Document, MAX_WIRE,
};

/// Everything painted in the text colour that is not a letter.
struct Lines(usize);
impl Painter for Lines {
    fn fill_alpha(&mut self, _: Rect, color: u32, _: u8, _: Rect) {
        self.0 += usize::from(color == 0xe9edf6);
    }
    fn text(&mut self, _: Rect, _: &str, _: u16, _: u32, _: Rect) {}
    fn line(&mut self, _: (i32, i32), _: (i32, i32), _: u32, _: Rect) {}
}

fn event(kind: u32, name: &str) -> Event {
    Event {
        kind,
        element: symbol(name),
        ..Event::EMPTY
    }
}

struct Nothing;
impl text_model::Model for Nothing {
    fn text(&self, _: u32, _: &mut text_model::Text) -> core::fmt::Result {
        Err(core::fmt::Error)
    }
    fn flag(&self, _: u32) -> Option<bool> {
        None
    }
}

#[test]
fn only_a_key_draws_the_ring_and_a_text_field_keeps_its_own() {
    let template = compile(
        r#"<main id="r"><button id="one" action="one">One</button><button id="two" action="two">Two</button><ui-text-input id="name" action="name">Name</ui-text-input></main>"#,
        "main { color: #e9edf6; } button { height: 30px; color: #e9edf6; } ui-text-input { height: 30px; color: #e9edf6; }",
    )
    .unwrap();
    let bound = |name: &str| {
        let mut view = Document::EMPTY;
        text_model::bind_into(&template, &Nothing, &mut view).unwrap();
        assert!(view.set_focus(symbol(name)));
        // A host that checks the view knows both states of it.
        assert!(text_model::matches(&template, &view, &Nothing));
        let mut wire = [0; MAX_WIRE];
        let len = view.encode(&mut wire).unwrap();
        assert_eq!(Document::decode(&wire[..len]).unwrap(), view);
        view
    };
    let ringed = |name: &str| {
        let view = bound(name);
        let mut lines = Lines(0);
        Scene::from_document(&view, 200, 120)
            .unwrap()
            .paint(&mut lines);
        // The caret of a field is one more.
        lines.0 >= 4
    };
    // Nothing has happened yet: the focus a program sets has no ring.
    assert!(!ringed("one"));
    // Tab shows it, and Enter there leaves it.
    focus::follow(&event(FOCUS, "one"));
    assert!(ringed("one"));
    focus::follow(&event(ACTIVATE, "one"));
    assert!(ringed("one"));
    // A press on another element takes it away. Scrolling changes nothing.
    focus::follow(&event(ACTIVATE, "two"));
    assert!(!ringed("two"));
    focus::follow(&event(SCROLL, "one"));
    assert!(!ringed("two"));
    // Pressed again, the same element still has none.
    focus::follow(&event(ACTIVATE, "two"));
    assert!(!ringed("two"));
    focus::follow(&event(FOCUS, "one"));
    assert!(ringed("one"));
    // A field shows where typing goes, whatever brought the focus there.
    for keyboard in [false, true] {
        focus::select(keyboard);
        assert!(ringed("name"));
    }
    // A ring without the focus is no valid view.
    let mut view = bound("one");
    view.nodes[1].state &= !state::FOCUSED;
    assert!(view.validate().is_err());
    // The next focus takes the ring along, and none is left without one.
    let mut view = bound("one");
    assert!(view.set_focus(symbol("two")));
    let ring = |view: &Document, at: usize| view.nodes[at].state & state::FOCUS_RING != 0;
    assert!(!ring(&view, 1) && ring(&view, 2));
    assert!(!view.set_focus(0));
    assert!(!ring(&view, 2));
}
