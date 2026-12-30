#![cfg(feature = "compiler")]
//! `ui-text-area`: the application's shown lines with a caret, a selection
//! and a position strip; editing keys, presses and drags reach it as events.
use osaiku_ui::{
    compiler::compile,
    input::{self, Key, PointerPhase::*},
    paint::{Painter, Scene},
    text_area::{self, edit},
    *,
};

const HTML: &str = r#"<main id="root"><button id="before" action="before">A</button><ui-text-area id="editor" action="editor"></ui-text-area></main>"#;
const CSS: &str = "main { padding:0px; gap:0px; } button { height:30px; } #editor { height:200px; padding:4px; font-size:16px; }";
const IDENTITY: Identity = Identity {
    epoch: 1,
    owner: 8,
    window: 4,
    incarnation: 2,
    revision: 7,
};

fn at(d: &Document, id: &str) -> usize {
    d.nodes[..d.len as usize]
        .iter()
        .position(|n| n.id == symbol(id))
        .unwrap()
}
fn area(text: &str, packed: u32, value: u16, focused: bool) -> Document {
    let mut d = compile(HTML, CSS).unwrap();
    let i = at(&d, "editor");
    d.set_text(i, text).unwrap();
    d.nodes[i].scroll_y = packed;
    d.nodes[i].value = value;
    if focused {
        assert!(d.set_focus(symbol("editor")));
    }
    d.validate().unwrap();
    d
}
/// Top left of the text box in window pixels.
fn origin(d: &Document, scene: &Scene<'_, layout::Layout>) -> (i32, i32) {
    let i = at(d, "editor");
    let p = scene.layout().nodes[i];
    let r = p.bounds.inset(d.insets(scene.layout().style(d, i)));
    (r.x, r.y)
}

#[test]
fn the_catalog_has_an_actionable_text_box_with_a_larger_text_bound() {
    let c = catalog::component("ui-text-area").unwrap();
    assert_eq!((c.kind, c.role), (Kind::TextArea, Role::TextBox));
    assert!(catalog::actionable(Kind::TextArea));
    let long = "x".repeat(MAX_AREA_TEXT);
    let d = area(&long, text_area::pack(0, 0, true), 10001, false);
    let mut wire = vec![0; MAX_WIRE];
    let n = d.encode(&mut wire).unwrap();
    let decoded = Document::decode(&wire[..n]).unwrap();
    let i = at(&d, "editor");
    assert_eq!(decoded.nodes[i].kind, Kind::TextArea);
    assert_eq!(decoded.text_of(i).len(), MAX_AREA_TEXT);
    // Other leaves keep their bound, and the area its own.
    let mut d = compile(HTML, CSS).unwrap();
    assert_eq!(d.set_text(at(&d, "before"), &long[..300]), Err(Error::Text));
    assert_eq!(
        d.set_text(at(&d, "editor"), &"x".repeat(MAX_AREA_TEXT + 1)),
        Err(Error::Text)
    );
}

#[test]
fn caret_and_anchor_must_fall_on_shown_character_boundaries() {
    let mut d = area("zażółć", text_area::pack(2, 0, true), 10001, false);
    let i = at(&d, "editor");
    // Inside the two bytes of 'ż'.
    d.nodes[i].scroll_y = text_area::pack(3, 0, true);
    assert_eq!(d.validate(), Err(Error::Value));
    d.nodes[i].scroll_y = text_area::pack(0, 40, true);
    assert_eq!(d.validate(), Err(Error::Value));
    d.nodes[i].scroll_y = text_area::PACKED_MAX + 1;
    assert_eq!(d.validate(), Err(Error::Value));
    // An area never scrolls as a box: its scroll_y is its caret.
    assert!(compile(HTML, "#editor { overflow:auto; }").is_err());
}

#[test]
fn keys_reach_a_focused_area_as_editing_and_text_events() {
    let d = area("ab\ncd", text_area::pack(1, 1, true), 10001, true);
    let scene = Scene::from_document(&d, 300, 300).unwrap();
    let key = |k| input::key_event(&d, &scene, IDENTITY, k);
    let e = key(Key::Edit(edit::LEFT | edit::SHIFT)).unwrap();
    assert_eq!(
        (e.kind, e.element, e.value, e.action),
        (input::EDIT, symbol("editor"), edit::LEFT | edit::SHIFT, 0)
    );
    // Enter breaks the line, Tab inserts a tab, pages move the caret.
    assert_eq!(key(Key::Activate).unwrap().value, edit::NEWLINE);
    assert_eq!(key(Key::Next).unwrap().value, edit::TAB);
    assert_eq!(key(Key::PageDown).unwrap().value, edit::PAGE_DOWN);
    assert_eq!(key(Key::Previous).unwrap().kind, input::FOCUS);
    let space = key(Key::Character(' ')).unwrap();
    assert_eq!((space.kind, space.value), (input::TEXT, ' ' as i32));
    assert_eq!(key(Key::Backspace).unwrap().kind, input::ERASE);
    // Unknown editing values are refused.
    assert!(key(Key::Edit(0)).is_none());
    // Without focus the area takes no editing keys.
    let unfocused = area("ab", text_area::pack(0, 0, true), 10001, false);
    let scene = Scene::from_document(&unfocused, 300, 300).unwrap();
    assert!(input::key_event(&unfocused, &scene, IDENTITY, Key::Edit(edit::LEFT)).is_none());
}

#[test]
fn an_area_with_letters_of_its_program_gives_the_place_of_a_press() {
    let html = HTML.replace("action=\"editor\"", "action=\"editor\" drag-pointer");
    let mut d = compile(&html, CSS).unwrap();
    let i = at(&d, "editor");
    // An empty one takes a press too, and a program can only choose this one state.
    d.validate().unwrap();
    d.set_text(i, "zażółć\nab").unwrap();
    d.nodes[i].value = 10001;
    d.validate().unwrap();
    for more in [state::TRACK_POINTER, state::KEY_INPUT] {
        let mut wrong = compile(&html, CSS).unwrap();
        wrong.nodes[i].state |= more;
        assert!(wrong.validate().is_err());
    }
    assert!(compile(
        &HTML.replace("action=\"before\"", "action=\"before\" drag-pointer"),
        CSS
    )
    .is_err());

    let scene = Scene::from_document(&d, 300, 300).unwrap();
    let (x0, y0) = origin(&d, &scene);
    let text = {
        let p = scene.layout().nodes[i];
        p.bounds.inset(d.insets(scene.layout().style(&d, i)))
    };
    let mut pointer = input::Pointer::EMPTY;
    let press = pointer
        .event(&d, &scene, IDENTITY, Press, x0 + 7, y0 + 21)
        .unwrap();
    assert_eq!(
        (press.kind, press.area_place()),
        (input::CARET, Some((7, 21)))
    );
    // Kept until release, and never outside the box.
    for (x, y, place) in [
        (x0 + 9, y0 + 3, (9, 3)),
        (x0 - 50, y0 - 50, (0, 0)),
        (x0 + 900, y0 + 900, (text.width - 1, text.height - 1)),
    ] {
        let drag = pointer.event(&d, &scene, IDENTITY, Move, x, y).unwrap();
        assert_eq!((drag.kind, drag.area_place()), (input::SELECT, Some(place)));
        drag.validate(IDENTITY, &d).unwrap();
    }
    // It stays a text: no event of a picture is one of this area.
    for kind in [input::IMAGE_DRAG, input::IMAGE_CANCEL, input::IMAGE_PRESS] {
        let forged = input::Event {
            kind,
            value: 0,
            ..press
        };
        assert!(forged.validate(IDENTITY, &d).is_err(), "{kind}");
    }
    let forged = input::Event { value: -1, ..press };
    assert!(forged.validate(IDENTITY, &d).is_err());
}

#[test]
fn a_press_puts_the_caret_and_a_drag_selects_until_release() {
    let text = "first line\nsecond";
    let d = area(text, text_area::pack(0, 0, true), 10001, false);
    let scene = Scene::from_document(&d, 300, 300).unwrap();
    let (x0, y0) = origin(&d, &scene);
    let line = text_area::line_height(16) as i32;
    let mut pointer = input::Pointer::EMPTY;
    let press = pointer
        .event(&d, &scene, IDENTITY, Press, x0 - 2, y0 + line + 2)
        .unwrap();
    assert_eq!((press.kind, press.value), (input::CARET, 11));
    assert!(pointer.captured());
    let end = text_area::x_of("second", 6, 16);
    let drag = pointer
        .event(&d, &scene, IDENTITY, Move, x0 + end + 40, y0 + line + 2)
        .unwrap();
    assert_eq!((drag.kind, drag.value), (input::SELECT, text.len() as i32));
    // The same offset is not sent twice; dragging above reaches the first row.
    assert!(pointer
        .event(&d, &scene, IDENTITY, Move, x0 + end + 50, y0 + line + 3)
        .is_none());
    let up = pointer
        .event(&d, &scene, IDENTITY, Move, x0 - 30, y0 - 50)
        .unwrap();
    assert_eq!(up.value, 0);
    assert!(pointer
        .event(&d, &scene, IDENTITY, Release, x0, y0)
        .is_none());
    assert!(!pointer.captured());
    // Offsets outside the shown part never validate.
    let bad = input::Event {
        value: text.len() as i32 + 1,
        ..press
    };
    assert_eq!(bad.validate(IDENTITY, &d), Err(Error::Value));
}

#[test]
fn the_position_strip_sends_values_and_follows_a_drag() {
    let text = "a\nb\nc";
    let d = area(text, text_area::pack(0, 0, true), 0, false);
    let scene = Scene::from_document(&d, 300, 300).unwrap();
    let i = at(&d, "editor");
    let p = scene.layout().nodes[i];
    let content = p.bounds.inset(d.insets(scene.layout().style(&d, i)));
    let g = text_area::geometry(content, 0);
    let track = g.track.unwrap();
    let mut pointer = input::Pointer::EMPTY;
    let press = pointer
        .event(&d, &scene, IDENTITY, Press, track.x + 4, track.y)
        .unwrap();
    assert_eq!(
        (press.kind, press.value, press.action),
        (input::VALUE, 0, symbol("editor"))
    );
    let bottom = pointer
        .event(
            &d,
            &scene,
            IDENTITY,
            Move,
            track.x + 200,
            track.bottom() + 90,
        )
        .unwrap();
    assert_eq!((bottom.kind, bottom.value), (input::VALUE, 10000));
    pointer.event(&d, &scene, IDENTITY, Release, 0, 0);
    // Without a position the strip is not drawn and a press there is text.
    let fits = area(text, text_area::pack(0, 0, true), 10001, false);
    let scene = Scene::from_document(&fits, 300, 300).unwrap();
    let e = input::pointer_event(&fits, &scene, IDENTITY, track.x + 4, track.y).unwrap();
    assert_eq!(e.kind, input::CARET);
}

#[test]
fn horizontal_scrollbar_values_round_trip_and_follow_a_drag() {
    let text = "a long line\nb";
    let mut d = area(text, text_area::pack(0, 0, true), 0, false);
    let i = at(&d, "editor");
    d.nodes[i].scroll_x = text_area::encode_horizontal_scroll(Some(0));
    d.validate().unwrap();
    let mut bytes = [0u8; MAX_WIRE];
    let len = d.encode(&mut bytes).unwrap();
    assert_eq!(Document::decode(&bytes[..len]).unwrap(), d);
    let scene = Scene::from_document(&d, 300, 300).unwrap();
    let p = scene.layout().nodes[i];
    let content = p.bounds.inset(d.insets(scene.layout().style(&d, i)));
    let g = text_area::geometry_with_scroll(content, 0, d.nodes[i].scroll_x);
    // The editor uses the same VALUE event for both axes.
    let vertical = g.track.unwrap();
    for y in [vertical.y, vertical.bottom() - 1] {
        let event = input::pointer_event(&d, &scene, IDENTITY, vertical.x + 3, y).unwrap();
        assert_eq!(event.kind, input::VALUE);
        assert_eq!(
            text_area::horizontal_scroll_event_position(event.value),
            None
        );
    }
    assert_eq!(
        text_area::horizontal_scroll_event_position(text_area::HORIZONTAL_SCROLL_EVENT_BASE),
        Some(0)
    );
    assert_eq!(
        text_area::horizontal_scroll_event_position(
            text_area::HORIZONTAL_SCROLL_EVENT_BASE + 10_000
        ),
        Some(10_000)
    );
    let side = g.horizontal_track.unwrap();
    assert!(side.bottom() <= content.bottom() && side.right() <= g.track.unwrap().x);
    let mut pointer = input::Pointer::EMPTY;
    let press = pointer
        .event(&d, &scene, IDENTITY, Press, side.x, side.y + 4)
        .unwrap();
    assert_eq!(
        (press.kind, press.value, press.action),
        (
            input::VALUE,
            text_area::HORIZONTAL_SCROLL_EVENT_BASE,
            symbol("editor")
        )
    );
    let right = pointer
        .event(&d, &scene, IDENTITY, Move, side.right() + 90, side.y - 70)
        .unwrap();
    assert_eq!(
        (right.kind, right.value),
        (
            input::VALUE,
            text_area::HORIZONTAL_SCROLL_EVENT_BASE + 10000
        )
    );
    pointer.event(&d, &scene, IDENTITY, Release, 0, 0);
    assert!(input::Event {
        value: text_area::HORIZONTAL_SCROLL_EVENT_BASE + 10001,
        ..press
    }
    .validate(IDENTITY, &d)
    .is_err());
    // Without a strip the same values are refused and the press is text.
    d.nodes[i].scroll_x = 0;
    assert!(press.validate(IDENTITY, &d).is_err());
    let scene = Scene::from_document(&d, 300, 300).unwrap();
    let e = input::pointer_event(&d, &scene, IDENTITY, side.x + 30, side.y + 4).unwrap();
    assert_eq!(e.kind, input::CARET);
    // Only a text area carries the field.
    d.nodes[0].scroll_x = 1;
    assert_eq!(d.validate(), Err(Error::Value));
}

#[derive(Default)]
struct Record {
    fills: Vec<(layout::Rect, u32, u8)>,
    texts: Vec<(i32, i32, String)>,
}
impl Painter for Record {
    fn fill_alpha(&mut self, rect: layout::Rect, color: u32, alpha: u8, clip: layout::Rect) {
        let r = rect.intersect(clip);
        if r.width != 0 && r.height != 0 {
            self.fills.push((r, color, alpha));
        }
    }
    fn text(&mut self, rect: layout::Rect, text: &str, _: u16, _: u32, _: layout::Rect) {
        self.texts.push((rect.x, rect.y, text.into()));
    }
    fn line(&mut self, _: (i32, i32), _: (i32, i32), _: u32, _: layout::Rect) {}
}

#[test]
fn paint_draws_rows_runs_the_selection_and_a_caret_only_with_focus() {
    let text = "ab\tc\nde";
    let line = text_area::line_height(16) as i32;
    for focused in [false, true] {
        let d = area(text, text_area::pack(7, 1, true), 10001, focused);
        let scene = Scene::from_document(&d, 300, 300).unwrap();
        let (x0, y0) = origin(&d, &scene);
        let mut record = Record::default();
        scene.paint(&mut record);
        let rows: Vec<_> = record
            .texts
            .iter()
            .filter(|(x, y, _)| *x >= x0 && *y >= y0)
            .map(|(x, y, t)| (x - x0, (y - y0) / line, t.as_str()))
            .collect();
        let stop = text_area::x_of("ab\tc", 3, 16);
        assert_eq!(rows, [(0, 0, "ab"), (stop, 0, "c"), (0, 1, "de")]);
        // The selection covers from 'b' to the end of the second row.
        let selection = record
            .fills
            .iter()
            .filter(|(r, _, _)| r.y == y0 && r.height == line as u32)
            .count();
        assert_eq!(selection, 1);
        let caret = record.fills.iter().any(|(r, _, _)| {
            r.width == 2 && r.y == y0 + line && r.x == x0 + text_area::x_of("de", 2, 16)
        });
        assert_eq!(caret, focused);
    }
}

#[test]
fn semantics_carry_a_bounded_label_and_no_percent() {
    let long = "ż".repeat(1000);
    let d = area(&long, text_area::pack(0, 0, true), 5000, false);
    let scene = Scene::from_document(&d, 300, 300).unwrap();
    let s = scene
        .semantics()
        .find(|s| s.id == symbol("editor"))
        .unwrap();
    assert!(s.text.len() <= MAX_LEAF_TEXT && s.text.len() >= MAX_LEAF_TEXT - 1);
    assert_eq!(s.value, None);
}

#[test]
fn escape_and_a_press_where_nothing_takes_it_reach_the_area_that_is_written_in() {
    let html = r#"<main id="root"><button id="before" action="before">A</button><button id="off" action="off" disabled>B</button><ui-text-area id="editor" action="editor"></ui-text-area></main>"#;
    let mut d = compile(html, CSS).unwrap();
    let i = at(&d, "editor");
    d.nodes[i].value = 10001;
    // An area that nobody writes in hears of neither.
    let events = |d: &Document| {
        let scene = Scene::from_document(d, 300, 400).unwrap();
        let press = |x, y| {
            input::Pointer::EMPTY
                .event(d, &scene, IDENTITY, Press, x, y)
                .map(|e| (e.element, e.kind, e.value))
        };
        [
            input::key_event(d, &scene, IDENTITY, Key::Cancel)
                .map(|e| (e.element, e.kind, e.value)),
            press(50, 380),
            press(50, 45),
            press(50, 10),
        ]
    };
    let button = Some((symbol("before"), input::ACTIVATE, 0));
    assert_eq!(events(&d), [None, None, None, button]);
    assert!(d.set_focus(symbol("editor")));
    let editor = |key| Some((symbol("editor"), input::EDIT, key));
    let away = editor(edit::AWAY);
    // A control that is off takes no press either.
    assert_eq!(events(&d), [editor(edit::ESCAPE), away, away, button]);
    // An open menu or dialog keeps both for itself.
    let html = r#"<main id="root"><ui-text-area id="editor" action="editor"></ui-text-area><ui-popup-menu id="menu" action="menu-close"><button id="ok" action="ok">OK</button></ui-popup-menu></main>"#;
    let mut d = compile(html, CSS).unwrap();
    let i = at(&d, "editor");
    d.nodes[i].value = 10001;
    assert!(d.set_focus(symbol("editor")));
    let close = Some((symbol("menu"), input::ACTIVATE, 0));
    assert_eq!(events(&d)[..2], [close, close]);
}

#[test]
fn a_line_wider_than_its_area_moves_only_as_far_as_the_caret_needs() {
    let text = "zdjęcie z bardzo długą nazwą.png";
    let (size, width) = (16, 100);
    let left = |caret, left| text_area::line_left(text, caret, left, size, width);
    assert_eq!(left(0, 0), 0);
    let end = left(text.len(), 0);
    let shown = &text[end..];
    let whole = text_area::x_of(shown, shown.len(), size);
    assert!(end > 0 && whole <= 98);
    // One letter more would not have fitted.
    let before = text[..end].char_indices().next_back().unwrap().0;
    assert!(text_area::x_of(&text[before..], text.len() - before, size) > 98);
    // The caret goes back within what is shown, and past its beginning.
    assert_eq!(left(end + 1, end), end);
    assert_eq!(left(3, end), 3);
    // What fits is shown from its start; a cut letter is never the first one.
    assert_eq!(text_area::line_left("abc", 3, 0, size, width), 0);
    assert_eq!(text_area::line_left("żółw", 8, 1, size, 400), 0);
}
