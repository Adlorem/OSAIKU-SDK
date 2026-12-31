#![cfg(feature = "compiler")]
//! A password field: the picture may have the characters, the view never does.
use osaiku_ui::{
    compiler::compile,
    image::{self, ImageSet},
    input::{self, Key},
    paint::Scene,
    password::{Password, ICONS},
    raster, state, symbol, text_size, Document, Identity, MAX_WIRE,
};

const HTML: &str = r#"<main id="root"><div class="password-box" id="box"><ui-text-input class="password-input" id="password" action="password">••••••</ui-text-input><ui-list-item class="password-eye" id="eye" action="password-eye"><ui-icon class="password-icon" id="eye-icon" src="tint-password-show"></ui-icon><span class="action-name" id="eye-name">Show password</span></ui-list-item></div><button id="cancel" action="escape">Cancel</button></main>"#;
const CSS: &str = "main { padding: 10px; gap: 10px; }";
const SIZE: (u32, u32) = (240, 120);

fn at(view: &Document, id: &str) -> usize {
    let mut nodes = view.nodes[..usize::from(view.len)].iter();
    nodes.position(|n| n.id == symbol(id)).unwrap()
}
fn pixels(view: &Document, private: Option<(u32, &str)>) -> Vec<u32> {
    let mut scene = Scene::from_document(view, SIZE.0, SIZE.1)
        .unwrap()
        .with_images(&ICONS);
    if let Some((element, text)) = private {
        scene = scene.with_private_text(element, text);
    }
    let mut out = vec![0; (SIZE.0 * SIZE.1 * 4) as usize];
    for (i, band) in out.chunks_mut((SIZE.0 * 4 * 16) as usize).enumerate() {
        raster::rows(&scene, i as u32 * 16, band).unwrap();
    }
    let pixel = |p: &[u8]| u32::from_le_bytes(p.try_into().unwrap());
    out.chunks_exact(4).map(pixel).collect()
}

#[test]
fn a_shown_password_is_in_the_picture_of_its_field_and_nowhere_else() {
    let view = compile(HTML, CSS).unwrap();
    let id = symbol("password");
    let (dots, shown) = (pixels(&view, None), pixels(&view, Some((id, "tajne1"))));
    let layout = Scene::from_document(&view, SIZE.0, SIZE.1).unwrap();
    let field = layout.layout().nodes[at(&view, "password")].bounds;
    let mut changed = 0;
    for (i, (a, b)) in dots.iter().zip(&shown).enumerate() {
        let (x, y) = (i as i32 % SIZE.0 as i32, i as i32 / SIZE.0 as i32);
        if a != b {
            changed += 1;
            assert!((field.x..field.right()).contains(&x), "{x} {y}");
            assert!((field.y..field.bottom()).contains(&y), "{x} {y}");
        }
    }
    assert!(changed > 20);
    // Text for an element that is no field stays out of the picture.
    assert_eq!(dots, pixels(&view, Some((symbol("cancel"), "tajne1"))));
    // Whoever reads the window gets the dots.
    let scene = Scene::from_document(&view, SIZE.0, SIZE.1)
        .unwrap()
        .with_private_text(id, "tajne1");
    assert!(scene.semantics().all(|part| !part.text.contains("tajne1")));
    assert!(scene.semantics().any(|part| part.text.contains("••••••")));
}

#[test]
fn the_eye_stands_in_the_field() {
    let view = compile(HTML, CSS).unwrap();
    let scene = Scene::from_document(&view, SIZE.0, SIZE.1).unwrap();
    let place = |id: &str| scene.layout().nodes[at(&view, id)];
    let (field, eye, frame) = (place("password"), place("eye"), place("box"));
    assert_eq!(field.bounds, field.clip, "nothing of the field is cut");
    assert_eq!(eye.bounds, eye.clip);
    assert_eq!(field.bounds.right(), eye.bounds.x);
    assert_eq!(eye.bounds.right(), frame.bounds.right() - 1);
    assert_eq!(frame.bounds.height, text_size::length(40));
    let middle = (eye.bounds.x + 19, eye.bounds.y + 19);
    assert_eq!(scene.hit(middle.0, middle.1), Some(symbol("eye")));
}

#[test]
fn escape_presses_the_button_that_leaves_and_an_absent_one_does_nothing() {
    let mut view = compile(HTML, CSS).unwrap();
    let id = Identity {
        epoch: 1,
        owner: 2,
        window: 3,
        incarnation: 4,
        revision: 5,
    };
    let press = |view: &Document| {
        let scene = Scene::from_document(view, SIZE.0, SIZE.1).unwrap();
        input::key_event(view, &scene, id, Key::Cancel)
    };
    let event = press(&view).unwrap();
    assert_eq!(
        (event.element, event.action, event.kind),
        (symbol("cancel"), symbol("escape"), input::ACTIVATE)
    );
    let cancel = at(&view, "cancel");
    for off in [state::DISABLED, state::HIDDEN] {
        view.nodes[cancel].state |= off;
        assert_eq!(press(&view), None);
        view.nodes[cancel].state &= !off;
    }
    assert!(press(&view).is_some());
}

#[test]
fn a_mask_fits_into_the_view_whatever_is_typed() {
    static BOTH: [ImageSet; ICONS.len() * 2] = image::join(&ICONS, &ICONS);
    assert_eq!(BOTH.len(), 4);
    let mut password = Password::<64>::EMPTY;
    while password.push('x') {}
    let mut view = compile(HTML, CSS).unwrap();
    let mut mask = String::new();
    password.mask(&mut mask).unwrap();
    view.set_text(at(&view, "password"), &mask).unwrap();
    let mut wire = vec![0; MAX_WIRE];
    let length = view.encode(&mut wire).unwrap();
    assert_eq!(Document::decode(&wire[..length]).unwrap(), view);
}
