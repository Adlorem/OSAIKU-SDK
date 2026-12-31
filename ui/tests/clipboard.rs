#![cfg(feature = "compiler")]
//! Where Ctrl+C, Ctrl+X and Ctrl+V go in a window, and the keys of a selection.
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
    press(html, focus, Key::Shortcut(symbol(name)))
}
fn press(html: &str, focus: &str, key: Key) -> Option<Event> {
    let css = "main { padding:0px; } button { height:30px; } ui-text-input { height:30px; } \
               ui-text-area { height:80px; } ui-icon { width:80px; height:60px; }";
    let mut view: Document = compile(&format!(r#"<main id="r">{html}</main>"#), css).unwrap();
    if !focus.is_empty() {
        assert!(view.set_focus(symbol(focus)));
    }
    let scene = Scene::from_document(&view, 400, 300).unwrap();
    let event = input::key_event(&view, &scene, ID, key)?;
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
    // In another way, which has a key only in a picture that takes the keyboard.
    for (press, name, letter, value) in [
        (Press::COPY_SPECIAL, "copy-special", 'C', edit::COPY),
        (Press::PASTE_SPECIAL, "paste-special", 'V', edit::PASTE),
    ] {
        assert_eq!(
            (press, press.action()),
            (Press::Chord(letter), symbol(name))
        );
        assert_eq!(Press::clipboard(symbol(name)), Some(press));
        for (kind, action, key) in [(ACTIVATE, symbol(name), 0), (KEY, 0, press.encode())] {
            let event = Event {
                kind,
                action,
                value: key,
                ..Event::EMPTY
            };
            assert_eq!(event.clipboard(), Some(value), "{name}");
        }
    }
    assert_eq!(Press::clipboard(symbol("undo")), None);
    assert_eq!(Press::Enter.action(), 0);
    assert_eq!(Press::Chord('c').action(), 0);
}

#[test]
fn ctrl_a_and_delete_mean_the_files_where_no_text_is_written() {
    const LIST: &str = r#"<button id="remove-it" action="delete-selection">Usuń</button><ui-popup-menu id="menu" action="menu-close" hidden><ui-menu-item id="all" action="select-all">Zaznacz wszystko</ui-menu-item></ui-popup-menu>"#;
    let all = format!("{FIELDS}{LIST}");
    let (every, delete) = (Key::Edit(edit::SELECT_ALL), Key::Edit(edit::DELETE));
    for focus in ["", "remove-it"] {
        let e = press(&all, focus, every).unwrap();
        assert_eq!((e.element, e.kind), (symbol("all"), COMMAND));
        assert_eq!(e.action, symbol("select-all"));
        let e = press(&all, focus, delete).unwrap();
        assert_eq!((e.element, e.kind), (symbol("remove-it"), ACTIVATE));
        assert_eq!(e.action, symbol("delete-selection"));
    }
    // The text that is being written keeps them, and nothing is deleted while a
    // name is typed.
    for (pressed, value) in [(every, edit::SELECT_ALL), (delete, edit::DELETE)] {
        let e = press(&all, "text", pressed).unwrap();
        assert_eq!((e.element, e.kind, e.value), (symbol("text"), EDIT, value));
        assert!(press(&all, "name", pressed).is_none());
        // Without such a control there is nothing to do, and an open menu holds
        // the keyboard.
        assert!(press(TOOLS, "", pressed).is_none());
        let open = all.replace(" hidden>", ">");
        assert_ne!(
            press(&open, "", pressed).map(|e| e.action),
            Some(symbol("delete-selection"))
        );
    }
    // With the keys that extend a selection they are not these commands.
    assert!(press(&all, "", Key::Edit(edit::DELETE | edit::CONTROL)).is_none());
    // F2 is a command like any other.
    let rename = r#"<button id="rename" action="rename-selection">Zmień nazwę</button>"#;
    let e = key(rename, "", "rename-selection").unwrap();
    assert_eq!((e.element, e.kind), (symbol("rename"), ACTIVATE));
    // A drawing surface still gets the keys that no control takes.
    let canvas =
        r#"<ui-icon id="canvas" src="canvas" action="canvas" track-pointer key-input></ui-icon>"#;
    assert_eq!(press(canvas, "", every).unwrap().kind, KEY);
}
