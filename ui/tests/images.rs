#![cfg(feature = "compiler")]
//! `ui-icon src`: host images, pre-rasterized at fixed sizes.
use osaiku_ui::{
    compiler::compile_unstyled as compile,
    image::{Image, ImageSet},
    layout::Rect,
    paint::{Painter, Scene},
};

static MARK_2: [u32; 4] = [0xffff_0000, 0x80ff_0000, 0x0000_0000, 0xff00_ff00];
static MARK_4: [u32; 16] = [0xff00_00ff; 16];
static IMAGES: [ImageSet; 1] = [ImageSet {
    name: "mark",
    images: &[
        Image {
            width: 2,
            height: 2,
            pixels: &MARK_2,
        },
        Image {
            width: 4,
            height: 4,
            pixels: &MARK_4,
        },
    ],
}];

#[derive(Default)]
struct Calls {
    fills: Vec<(Rect, u32, u8)>,
    images: Vec<(Rect, u16)>,
}
impl Painter for Calls {
    fn fill_alpha(&mut self, rect: Rect, color: u32, alpha: u8, _: Rect) {
        self.fills.push((rect, color, alpha));
    }
    fn text(&mut self, _: Rect, _: &str, _: u16, _: u32, _: Rect) {}
    fn line(&mut self, _: (i32, i32), _: (i32, i32), _: u32, _: Rect) {}
}

/// Records images instead of expanding them, as a recipe planner does.
#[derive(Default)]
struct Retained(Calls);
impl Painter for Retained {
    fn fill_alpha(&mut self, rect: Rect, color: u32, alpha: u8, clip: Rect) {
        self.0.fill_alpha(rect, color, alpha, clip);
    }
    fn text(&mut self, _: Rect, _: &str, _: u16, _: u32, _: Rect) {}
    fn line(&mut self, _: (i32, i32), _: (i32, i32), _: u32, _: Rect) {}
    fn image(&mut self, at: Rect, image: &'static Image, _: Rect) {
        self.0.images.push((at, image.width));
    }
}

fn icon(src: &str, side: u32) -> osaiku_ui::Document {
    compile(
        &format!(r#"<main id="r"><ui-icon id="i" src="{src}"></ui-icon></main>"#),
        &format!("ui-icon {{ width: {side}px; height: {side}px; }}"),
    )
    .unwrap()
}

#[test]
fn icon_src_names_a_host_image_and_takes_no_text() {
    let view = icon("mark", 8);
    assert_eq!(view.text_of(1), "mark");
    for markup in [
        r#"<main id="r"><ui-icon id="i" src="mark">x</ui-icon></main>"#,
        r#"<main id="r"><ui-icon id="i" src="a b"></ui-icon></main>"#,
        r#"<main id="r"><ui-icon id="i" src=""></ui-icon></main>"#,
        r#"<main id="r"><span id="s" src="mark"></span></main>"#,
    ] {
        assert!(compile(markup, "").is_err(), "{markup}");
    }
}

#[test]
fn icons_take_the_largest_size_that_fits_and_otherwise_keep_the_square() {
    let paint = |view: &osaiku_ui::Document, images: &'static [ImageSet]| {
        let mut calls = Retained::default();
        Scene::from_document(view, 40, 40)
            .unwrap()
            .with_images(images)
            .paint(&mut calls);
        calls.0
    };
    // 5 px fits the 4 px size, centred; 3 px only the 2 px one.
    assert_eq!(paint(&icon("mark", 5), &IMAGES).images[0].1, 4);
    assert_eq!(paint(&icon("mark", 3), &IMAGES).images[0].1, 2);
    // Too small for any size, an unknown name, or no host images: the square.
    for calls in [
        paint(&icon("mark", 1), &IMAGES),
        paint(&icon("other", 8), &IMAGES),
        paint(&icon("mark", 8), &[]),
    ] {
        assert!(calls.images.is_empty());
        assert_eq!(calls.fills.len(), 1);
    }
}

#[test]
fn default_image_runs_skip_transparent_pixels_and_respect_the_clip() {
    let mut calls = Calls::default();
    let at = Rect {
        x: 10,
        y: 20,
        width: 2,
        height: 2,
    };
    calls.image(at, &IMAGES[0].images[0], at);
    assert_eq!(
        calls.fills,
        [
            (
                Rect {
                    x: 10,
                    y: 20,
                    width: 1,
                    height: 1
                },
                0xff_0000,
                255
            ),
            (
                Rect {
                    x: 11,
                    y: 20,
                    width: 1,
                    height: 1
                },
                0xff_0000,
                128
            ),
            (
                Rect {
                    x: 11,
                    y: 21,
                    width: 1,
                    height: 1
                },
                0x00_ff00,
                255
            ),
        ]
    );
    let mut clipped = Calls::default();
    let at = Rect {
        width: 4,
        height: 4,
        ..at
    };
    clipped.image(at, &IMAGES[0].images[1], Rect { width: 1, ..at });
    // Four rows of one visible column, and nothing beside it.
    assert_eq!(clipped.fills.iter().map(|(r, ..)| r.height).sum::<u32>(), 4);
    assert!(clipped
        .fills
        .iter()
        .all(|(r, ..)| r.width == 1 && r.x == 10));
}

#[test]
fn a_host_image_backs_a_container_centred_under_its_children() {
    let view = compile(
        r#"<main id="r"><div id="d"><span id="s">x</span></div><div id="none"></div></main>"#,
        "div { width: 6px; height: 4px; background-image: image(0); }
         #none { background-image: image(1); }",
    )
    .unwrap();
    let mut retained = Retained::default();
    Scene::from_document(&view, 6, 8)
        .unwrap()
        .with_images(&IMAGES)
        .paint(&mut retained);
    // The largest size that fits the 6x4 box, centred; a missing set draws
    // nothing; the child's text comes after the image.
    assert_eq!(
        retained.0.images,
        [(
            Rect {
                x: 1,
                y: 0,
                width: 4,
                height: 4
            },
            4
        )]
    );
    for value in ["image(8)", "image(-1)", "image()", "image(mark)"] {
        assert!(
            compile(
                r#"<main id="r"><div id="d"></div></main>"#,
                &format!("div {{ background-image: {value}; }}"),
            )
            .is_err(),
            "{value}"
        );
    }
}

static INK: [u32; 4] = [0xffe0_e0e0; 4];
static PAPER_INK: [u32; 9] = [0xff40_3020; 9];
static THEMED: [ImageSet; 2] = [
    ImageSet {
        name: "glyph",
        images: &[Image {
            width: 2,
            height: 2,
            pixels: &INK,
        }],
    },
    ImageSet {
        name: "glyph.light",
        images: &[Image {
            width: 3,
            height: 3,
            pixels: &PAPER_INK,
        }],
    },
];

#[test]
fn the_light_palette_prefers_a_light_variant_of_the_same_name() {
    let paint = |src: &str, theme: osaiku_ui::theme::Theme| {
        let mut calls = Retained::default();
        Scene::from_document(&icon(src, 8), 40, 40)
            .unwrap()
            .with_theme(theme)
            .with_images(&THEMED)
            .paint(&mut calls);
        calls.0.images
    };
    use osaiku_ui::theme::Theme;
    assert_eq!(paint("glyph", Theme::Dark)[0].1, 2);
    assert_eq!(paint("glyph", Theme::Contrast)[0].1, 2);
    assert_eq!(paint("glyph", Theme::Light)[0].1, 3);
    // Without a variant the light palette keeps the plain image; a variant is
    // never found by a prefix of its name.
    assert_eq!(paint("glyph.light", Theme::Dark)[0].1, 3);
    assert!(paint("glyp", Theme::Light).is_empty());
}

/// What is drawn: pictures by their place and width, and texts by their place.
#[derive(Default)]
struct Parts {
    images: Vec<(Rect, u16)>,
    texts: Vec<(Rect, String)>,
}
impl Painter for Parts {
    fn fill_alpha(&mut self, _: Rect, _: u32, _: u8, _: Rect) {}
    fn text(&mut self, at: Rect, text: &str, _: u16, _: u32, _: Rect) {
        self.texts.push((at, text.into()));
    }
    fn line(&mut self, _: (i32, i32), _: (i32, i32), _: u32, _: Rect) {}
    fn image(&mut self, at: Rect, image: &'static Image, _: Rect) {
        self.images.push((at, image.width));
    }
}
fn parts(view: &osaiku_ui::Document) -> (Parts, Vec<Rect>) {
    let mut parts = Parts::default();
    let scene = Scene::from_document(view, 200, 200)
        .unwrap()
        .with_images(&IMAGES);
    scene.paint(&mut parts);
    let places = scene.layout().nodes[..view.len as usize].iter();
    (parts, places.map(|p| p.bounds).collect())
}

#[test]
fn a_button_has_its_picture_beside_its_words_or_alone() {
    let html = r#"<main id="r"><button id="a" action="a" src="mark">Save</button><button id="b" action="b" src="mark" icon-only>Save</button><button id="c" action="c" src="none">Save</button></main>"#;
    let css = "button { width: fit-content; height: 30px; font-size: 16px; vertical-align: middle; } #b { width: 36px; padding: 8px; }";
    let view = compile(html, css).unwrap();
    let (drawn, places) = parts(&view);
    let words = osaiku_ui::font::ui_font_text_width("Save", 16);
    // 20 px for the picture and 8 between the two.
    assert_eq!(places[1].width, 28 + words);
    assert_eq!(places[2].width, 36);
    assert_eq!(drawn.images.len(), 2);
    assert_eq!(drawn.images[0].0.x, 8);
    // Alone it lies in the middle, and its words are still there to be read out.
    assert_eq!((drawn.images[1].0.x, drawn.images[1].0.y), (16, 43));
    let texts: Vec<_> = drawn
        .texts
        .iter()
        .map(|(at, text)| (at.x, &**text))
        .collect();
    // A picture that the program does not have leaves the words alone.
    assert_eq!(texts, [(28, "Save"), (0, "Save")]);
    let scene = Scene::from_document(&view, 200, 200).unwrap();
    assert!(scene
        .semantics()
        .filter(|s| s.action != 0)
        .all(|s| s.text == "Save" && s.value.is_none()));
    // It travels, and the words can change without the picture.
    let mut bytes = [0; osaiku_ui::MAX_WIRE];
    let len = view.encode(&mut bytes).unwrap();
    assert_eq!(osaiku_ui::Document::decode(&bytes[..len]).unwrap(), view);
    let mut other = view;
    other.set_text(1, "Zapisz").unwrap();
    assert_eq!(parts(&other).0.images.len(), 2);
    other.nodes[1].set_icon("", false);
    other.validate().unwrap();
    assert_eq!(parts(&other).0.images.len(), 1);
    for markup in [
        r#"<main id="r"><button id="b" action="b" icon-only>x</button></main>"#,
        r#"<main id="r"><p id="p" icon-only>x</p></main>"#,
        r#"<main id="r"><button id="b" action="b" src="a b">x</button></main>"#,
    ] {
        assert!(compile(markup, "").is_err(), "{markup}");
    }
}

#[test]
fn a_text_that_wraps_is_as_high_as_its_lines() {
    let text = "Ala ma kota, a kot ma Alę i jej psa";
    let html = format!(
        r#"<main id="r"><div id="row"><p id="note">{text}</p><p id="side">x</p></div><p id="after">x</p></main>"#
    );
    let css = "main { padding: 0px; } #row { flex-direction: row; gap: 10px; } p { font-size: 16px; } #note { text-wrap: wrap; padding: 5px; } #side { width: 90px; }";
    let view = compile(&html, css).unwrap();
    let (drawn, places) = parts(&view);
    let id = |name: &str| {
        (0..view.len as usize)
            .find(|i| view.nodes[*i].id == osaiku_ui::symbol(name))
            .unwrap()
    };
    let lines: Vec<_> = drawn.texts.iter().filter(|(_, t)| t != "x").collect();
    assert!(lines.len() > 2, "{:?}", drawn.texts);
    let whole: Vec<_> = lines.iter().map(|(_, t)| &**t).collect();
    assert_eq!(whole.join(" "), text);
    for (row, (at, line)) in lines.iter().enumerate() {
        assert_eq!((at.x, at.y), (5, 5 + 20 * row as i32));
        assert!(osaiku_ui::font::ui_font_text_width(line, 16) <= 90);
    }
    assert_eq!(places[id("note")].height, 10 + 20 * lines.len() as u32);
    assert_eq!(places[id("after")].y, 10 + 20 * lines.len() as i32);
}
