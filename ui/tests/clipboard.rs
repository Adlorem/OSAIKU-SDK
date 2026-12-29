#![cfg(feature = "compiler")]
//! Where Ctrl+C, Ctrl+X and Ctrl+V go in a window.
use osaiku_ui::{
    compiler::compile,
    input::{self, keys::Press, Event, Key, ACTIVATE, COMMAND, EDIT, FIELD, KEY},
    paint::Scene,
    symbol,
    text_area::edit,
    Document, Identity,
};

const ID: Identity = Identity {
    epoch: 1,
    owner: 8,
    window: 4,
    incarnation: 2,
    revision: 7,
};
/// What `name` does in a window with this content while `focus` has the focus.
fn key(html: &str, focus: &str, name: &str) -> Option<Event> {
    let css = "main { padding:0px; } button { height:30px; } ui-text-input { height:30px; } \
               ui-text-area { height:80px; } ui-icon { width:80px; height:60px; }";
    let mut view: Document = compile(&format!(r#"<main id="r">{html}</main>"#), css).unwrap();
    if !focus.is_empty() {
        assert!(view.set_focus(symbol(focus)));
    }
    let scene = Scene::from_document(&view, 400, 300).unwrap();
    let event = input::key_event(&view, &scene, ID, Key::Shortcut(symbol(name)))?;
    event.validate(ID, &view).unwrap();
    Some(event)
}

const FIELDS: &str = r#"<ui-text-input id="name" action="name">Ala</ui-text-input><ui-text-area id="text" action="text">kot</ui-text-area>"#;
const TOOLS: &str = r#"<button id="cut-it" action="cut">Wytnij</button><button id="copy-it" action="copy">Kopiuj</button><button id="paste-it" action="paste">Wklej</button>"#;
const MENU: &str = r#"<ui-popup-menu id="menu" action="menu-close" hidden><ui-menu-item id="menu-copy" action="copy">Kopiuj</ui-menu-item></ui-popup-menu>"#;

#[test]
fn the_text_that_is_being_written_comes_first() {
    let all = format!("{FIELDS}{TOOLS}");
    for (name, value) in [
        ("cut", edit::CUT),
        ("copy", edit::COPY),
        ("paste", edit::PASTE),
    ] {
        let e = key(&all, "text", name).unwrap();
        assert_eq!((e.element, e.kind, e.value), (symbol("text"), EDIT, value));
        assert_eq!(e.clipboard(), Some(value));
        let e = key(&all, "name", name).unwrap();
        assert_eq!((e.element, e.kind, e.value), (symbol("name"), FIELD, value));
        assert_eq!(e.clipboard(), Some(value));
        // Nothing is being written: the button of the window.
        for focus in ["", "cut-it"] {
            let e = key(&all, focus, name).unwrap();
            assert_eq!((e.kind, e.action), (ACTIVATE, symbol(name)));
            assert_eq!(e.element, symbol(&format!("{name}-it")));
            assert_eq!(e.clipboard(), Some(value));
        }
        assert!(key(FIELDS, "", name).is_none());
    }
}

#[test]
fn a_closed_menu_and_then_a_drawing_surface_take_them() {
    let e = key(MENU, "", "copy").unwrap();
    assert_eq!((e.kind, e.action), (COMMAND, symbol("copy")));
    assert_eq!(e.clipboard(), Some(edit::COPY));
    assert!(key(MENU, "", "paste").is_none());
    let canvas =
        r#"<ui-icon id="canvas" src="canvas" action="canvas" track-pointer key-input></ui-icon>"#;
    let e = key(canvas, "", "paste").unwrap();
    assert_eq!((e.element, e.kind), (symbol("canvas"), KEY));
    assert_eq!(Press::decode(e.value), Some(Press::PASTE));
    assert_eq!(e.clipboard(), Some(edit::PASTE));
    let e = key(&format!("{canvas}{MENU}"), "", "copy").unwrap();
    assert_eq!(e.kind, COMMAND);
    // Other keys there have nothing to do with the clipboard.
    let e = key(canvas, "", "undo").unwrap();
    assert_eq!(e.clipboard(), None);
}

#[test]
fn the_names_of_the_three_keys_are_those_of_the_actions() {
    for (press, name, value) in [
        (Press::CUT, "cut", edit::CUT),
        (Press::COPY, "copy", edit::COPY),
        (Press::PASTE, "paste", edit::PASTE),
    ] {
        assert_eq!(press, Press::named(name));
        assert_eq!(press.action(), symbol(name));
        assert_eq!(Press::clipboard(symbol(name)), Some(press));
        assert_eq!(edit::clipboard(symbol(name)), Some(value));
    }
    assert_eq!(Press::clipboard(symbol("undo")), None);
    assert_eq!(Press::Enter.action(), 0);
}
