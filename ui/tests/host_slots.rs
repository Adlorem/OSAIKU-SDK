#![cfg(feature = "compiler")]
use osaiku_ui::{
    compiler::compile,
    layout::{HostSlot, Rect},
    paint::Scene,
    symbol, Error,
};
fn slot(id: &str, x: i32, width: u32) -> HostSlot {
    HostSlot {
        id: symbol(id),
        bounds: Rect {
            x,
            y: 0,
            width,
            height: 40,
        },
    }
}
#[test]
fn host_slots_clip_descendants_and_share_input_semantic_geometry() {
    let doc = compile(r#"<main id="r"><section id="a"><button id="b" action="go">OK</button></section><section id="c" disabled><button id="d" action="no">No</button></section></main>"#, "button { width: 200px; height: 40px; }").unwrap();
    let scene = Scene::in_slots(&doc, 100, 40, &[slot("a", 0, 40), slot("c", 60, 40)]).unwrap();
    assert_eq!(scene.hit(39, 20), Some(symbol("b")));
    assert_eq!(scene.hit(40, 20), None);
    assert_eq!(scene.hit(70, 20), None);
    let b = scene.semantics().find(|s| s.id == symbol("b")).unwrap();
    assert_eq!(b.visible_bounds.width, 40);
    assert_eq!(b.parent, Some(symbol("a")));
    assert!(b.clipped);
}
#[test]
fn invalid_host_replacement_cannot_produce_a_partial_scene() {
    let doc = compile(r#"<main id="r"><section id="a"><span id="b">B</span></section><section id="c"></section></main>"#, "").unwrap();
    for slots in [
        vec![slot("a", 0, 40)],
        vec![slot("a", 0, 40), slot("a", 50, 40)],
        vec![slot("b", 0, 40), slot("c", 60, 40)],
    ] {
        assert!(matches!(
            Scene::in_slots(&doc, 100, 40, &slots),
            Err(Error::Structure)
        ));
    }
    assert!(matches!(
        Scene::in_slots(&doc, 100, 40, &[slot("a", -1, 40), slot("c", 60, 40)]),
        Err(Error::Limit)
    ));
    assert!(matches!(
        Scene::in_slots(&doc, 100, 40, &[slot("a", 0, 40), slot("c", 61, 40)]),
        Err(Error::Limit)
    ));
    assert!(Scene::in_slots(&doc, 100, 40, &[slot("a", 0, 40), slot("c", 60, 40)]).is_ok());
}

#[test]
fn borrowed_host_text_is_literal_and_matches_painted_semantics() {
    use osaiku_ui::paint::Painter;
    #[derive(Default)]
    struct Text(Vec<String>);
    impl Painter for Text {
        fn fill_alpha(&mut self, _: Rect, _: u32, _: u8, _: Rect) {}
        fn text(&mut self, _: Rect, text: &str, _: u16, _: u32, _: Rect) {
            self.0.push(text.into());
        }
        fn line(&mut self, _: (i32, i32), _: (i32, i32), _: u32, _: Rect) {}
    }
    let doc = compile(
        r#"<main id="r"><span id="label" bind:text="title">Default</span></main>"#,
        "",
    )
    .unwrap();
    let scene = Scene::from_document(&doc, 200, 40)
        .unwrap()
        .with_text_binding(symbol("title"), "<b>Żółć</b>")
        .unwrap();
    let mut painter = Text::default();
    scene.paint(&mut painter);
    assert_eq!(painter.0, ["<b>Żółć</b>"]);
    assert_eq!(scene.semantics().nth(1).unwrap().text, "<b>Żółć</b>");
    assert_eq!(doc.text_of(1), "Default");
    assert!(matches!(
        Scene::from_document(&doc, 200, 40)
            .unwrap()
            .with_text_binding(symbol("missing"), "data"),
        Err(Error::Binding)
    ));
}

#[test]
fn all_eight_host_bindings_keep_their_full_symbols_and_share_text() {
    use osaiku_ui::{layout::Layout, MAX_LEAF_TEXT};

    let mut markup = String::from(r#"<main id="root">"#);
    for i in 0..9 {
        markup.push_str(&format!(
            r#"<span id="s{i}" bind:text="b{i}">fallback</span>"#
        ));
    }
    markup.push_str(r#"<span id="again" bind:text="b0"></span></main>"#);
    let doc = compile(&markup, "").unwrap();
    let mut layout = Layout::EMPTY;
    let longest = "Ż".repeat(MAX_LEAF_TEXT / 2);
    let values = [longest.as_str(), "", "2", "3", "4", "5", "6", "7"];
    let mut scene = Scene::prepare(&doc, 320, 400, &mut layout).unwrap();
    for (i, text) in values.iter().enumerate().rev() {
        scene = scene
            .with_text_binding(symbol(&format!("b{i}")), text)
            .unwrap();
    }
    let labels: Vec<_> = scene.semantics().skip(1).map(|s| s.text).collect();
    assert_eq!(labels[..8], values);
    assert_eq!(labels[8], "fallback");
    assert_eq!(labels[9], longest);
    assert!(matches!(
        scene.with_text_binding(symbol("b8"), "9"),
        Err(Error::Limit)
    ));
    let fresh = || Scene::from_document(&doc, 320, 400).unwrap();
    assert!(matches!(
        fresh()
            .with_text_binding(symbol("b0"), "first")
            .unwrap()
            .with_text_binding(symbol("b0"), "second"),
        Err(Error::Binding)
    ));
    assert!(matches!(
        fresh().with_text_binding(0, ""),
        Err(Error::Binding)
    ));
    assert!(matches!(
        fresh().with_text_binding(symbol("b0"), &"x".repeat(MAX_LEAF_TEXT + 1)),
        Err(Error::Text)
    ));
}

#[test]
fn host_binding_can_start_at_the_last_document_node() {
    use osaiku_ui::MAX_NODES;

    let mut markup = String::from(r#"<main id="root">"#);
    for i in 1..MAX_NODES - 1 {
        markup.push_str(&format!(r#"<span id="s{i}"></span>"#));
    }
    markup.push_str(r#"<span id="last" bind:text="label"></span></main>"#);
    let doc = compile(&markup, "").unwrap();
    assert_eq!(usize::from(doc.len), MAX_NODES);
    let scene = Scene::from_document(&doc, 320, 400)
        .unwrap()
        .with_text_binding(symbol("label"), "Żółć")
        .unwrap();
    assert_eq!(scene.semantics().last().unwrap().text, "Żółć");
}
