#![cfg(feature = "compiler")]
//! Input that an element asks for: the secondary button with `context-menu`, keys
//! held together with `key-input="all"`, and the wheel with Ctrl or Shift.
use osaiku_ui::{
    compiler::compile_unstyled as compile,
    input::{
        self,
        keys::{Named, Press, ALT, CONTROL, SHIFT},
        Event, Key, PointerPhase, ACTIVATE, CONTEXT, FOCUS, KEY,
    },
    paint::Scene,
    state, symbol, Document, Identity, MAX_WIRE,
};

const IDENTITY: Identity = Identity {
    epoch: 1,
    owner: 8,
    window: 4,
    incarnation: 2,
    revision: 7,
};
const HTML: &str = r#"<main id="root"><ui-icon id="canvas" src="picture-sheet" action="canvas" key-input="all" context-menu></ui-icon><button id="tab" action="tab" context-menu>Sheet</button><button id="other" action="other">Other</button><ui-text-area id="line" action="line" context-menu>abc</ui-text-area><button id="in" action="zoom-in">+</button><button id="left" action="wheel-left">.</button><button id="up" action="wheel-up">.</button><ui-popup-menu id="menu" action="menu-close"><ui-menu-item id="cut" action="cut">Cut</ui-menu-item></ui-popup-menu></main>"#;
const CSS: &str = "main { padding:0px; } ui-icon { width:200px; height:100px; padding:10px; } button { height:20px; } ui-text-area { height:40px; padding:5px; } #menu { width:100px; } ui-menu-item { height:20px; }";

fn at(d: &Document, id: &str) -> usize {
    (0..d.len as usize)
        .find(|i| d.nodes[*i].id == symbol(id))
        .unwrap()
}
fn view(open: bool) -> Document {
    let mut d = compile(HTML, CSS).unwrap();
    let menu = at(&d, "menu");
    d.nodes[menu].set_popup_anchor(40, 40);
    if !open {
        d.nodes[menu].state |= state::HIDDEN;
    }
    d
}
fn secondary(d: &Document, x: i32, y: i32) -> Option<Event> {
    input::secondary_event(
        d,
        &Scene::from_document(d, 300, 400).unwrap(),
        IDENTITY,
        x,
        y,
    )
}

#[test]
fn the_secondary_button_reaches_what_asks_for_it_with_its_place() {
    let d = view(false);
    let event = secondary(&d, 35, 70).unwrap();
    assert_eq!((event.kind, event.element), (CONTEXT, symbol("canvas")));
    assert_eq!(event.action, symbol("canvas"));
    // The place in the picture, without the padding around it.
    assert_eq!(event.image_position(), Some((25, 60)));
    let shifted = event.with_modifiers(&d, SHIFT);
    assert_eq!(shifted.modifiers(), SHIFT);
    assert_eq!(shifted.image_position(), Some((25, 60)));
    assert_eq!(secondary(&d, 5, 105).unwrap().element, symbol("tab"));
    let line = secondary(&d, 12, 150).unwrap();
    assert_eq!(line.element, symbol("line"));
    // A button that asks for nothing, and one that is off.
    assert_eq!(secondary(&d, 5, 125), None);
    let mut off = d;
    let tab = at(&off, "tab");
    off.nodes[tab].state |= state::DISABLED;
    assert_eq!(secondary(&off, 5, 105), None);
}

#[test]
fn beside_an_open_menu_it_opens_another_one_or_closes_it() {
    let d = view(true);
    // On the menu itself nothing happens.
    assert_eq!(secondary(&d, 50, 45), None);
    assert_eq!(secondary(&d, 5, 5).unwrap().kind, CONTEXT);
    let close = secondary(&d, 5, 125).unwrap();
    assert_eq!((close.kind, close.action), (ACTIVATE, symbol("menu-close")));
    // A dialog keeps what is beneath it to itself.
    let html = r#"<main id="r"><ui-icon id="i" src="a" action="i" context-menu></ui-icon><ui-popup-menu id="p" action="close"><button id="ok" action="ok">OK</button></ui-popup-menu></main>"#;
    let mut dialog = compile(html, "ui-icon { width:200px; height:200px; }").unwrap();
    let popup = at(&dialog, "p");
    dialog.nodes[popup].set_popup_anchor(100, 100);
    assert_eq!(secondary(&dialog, 5, 5), None);
}

#[test]
fn an_event_nobody_asked_for_is_refused() {
    let d = view(false);
    for (element, kind, value) in [
        ("other", CONTEXT, 0),
        ("tab", KEY, Press::Held(Named::F(4), 0).encode()),
    ] {
        let event = Event {
            target: IDENTITY,
            element: symbol(element),
            kind,
            value,
            action: symbol(element),
        };
        assert!(event.validate(IDENTITY, &d).is_err(), "{element}");
    }
    // What is asked for travels with the view.
    let mut bytes = [0; MAX_WIRE];
    let len = d.encode(&mut bytes).unwrap();
    assert_eq!(Document::decode(&bytes[..len]).unwrap(), d);
    for markup in [
        r#"<main id="r"><button id="b" context-menu>x</button></main>"#,
        r#"<main id="r"><ui-icon id="i" src="a" action="i" key-input="most"></ui-icon></main>"#,
        r#"<main id="r"><ui-popup-menu id="p" action="c" context-menu></ui-popup-menu></main>"#,
    ] {
        assert!(compile(markup, "").is_err(), "{markup}");
    }
}

#[test]
fn held_keys_go_to_the_picture_that_wants_all_and_nowhere_else() {
    let d = view(false);
    let press = |d: &Document, key| {
        let scene = Scene::from_document(d, 300, 400).unwrap();
        input::key_event(d, &scene, IDENTITY, key)
    };
    for (named, modifiers) in [
        (Named::Enter, SHIFT),
        (Named::Enter, CONTROL | ALT),
        (Named::PageUp, CONTROL),
        (Named::PageDown, CONTROL),
        (Named::F(1), 0),
        (Named::F(4), 0),
        (Named::F(12), SHIFT),
    ] {
        let event = press(&d, Key::Held(named, modifiers)).unwrap();
        assert_eq!((event.kind, event.element), (KEY, symbol("canvas")));
        assert_eq!(
            Press::decode(event.value),
            Some(Press::Held(named, modifiers))
        );
    }
    // Tab as well, until something has the focus.
    for (key, modifiers) in [(Key::Next, 0), (Key::Previous, SHIFT)] {
        let event = press(&d, key).unwrap();
        let tab = Press::Held(Named::Tab, modifiers);
        assert_eq!((event.kind, event.element), (KEY, symbol("canvas")));
        assert_eq!(Press::decode(event.value), Some(tab));
        let mut focused = view(false);
        focused.set_focus(symbol("tab"));
        assert_eq!(press(&focused, key).unwrap().kind, FOCUS);
        assert_eq!(press(&view(true), key).unwrap().kind, FOCUS);
    }
    for wrong in [
        5 << 24,
        5 << 24 | 16 << 8,
        5 << 24 | 29 << 8,
        5 << 24 | 1 << 8 | 8,
    ] {
        assert_eq!(Press::decode(wrong), None);
    }
    // Without such a picture Shift+Enter is Enter, and the others are nothing.
    let plain = compile(
        r#"<main id="r"><button id="b" action="go">Go</button><ui-icon id="i" src="a" action="i" key-input></ui-icon></main>"#,
        "",
    )
    .unwrap();
    assert_eq!(press(&plain, Key::Held(Named::F(4), 0)), None);
    assert_eq!(press(&plain, Key::Next).unwrap().kind, FOCUS);
    assert_eq!(press(&plain, Key::Held(Named::Enter, CONTROL)), None);
    let enter = press(&plain, Key::Held(Named::Enter, SHIFT)).unwrap();
    assert_eq!(Press::decode(enter.value), Some(Press::Enter));
    let mut focused = plain;
    focused.set_focus(symbol("b"));
    let enter = press(&focused, Key::Held(Named::Enter, SHIFT)).unwrap();
    assert_eq!((enter.kind, enter.action), (ACTIVATE, symbol("go")));
}

#[test]
fn the_wheel_zooms_with_control_and_goes_sideways_with_shift() {
    let d = view(false);
    let scene = Scene::from_document(&d, 300, 400).unwrap();
    let wheel = |phase, modifiers| {
        input::wheel_event(&d, &scene, IDENTITY, phase, modifiers).map(|event| event.action)
    };
    use PointerPhase::{WheelDown, WheelUp};
    assert_eq!(wheel(WheelUp, 0), Some(symbol("wheel-up")));
    assert_eq!(wheel(WheelUp, CONTROL), Some(symbol("zoom-in")));
    assert_eq!(wheel(WheelUp, SHIFT), Some(symbol("wheel-left")));
    // Without a button for it the command goes to the picture, as with its keys.
    assert_eq!(wheel(WheelDown, CONTROL), Some(symbol("canvas")));
    // Nobody here takes these, and none of them turns into something else.
    assert_eq!(wheel(WheelDown, 0), None);
    assert_eq!(wheel(WheelDown, SHIFT), None);
}
