//! Views with larger text. The size of text is one for the whole process, so this
//! test has a process of its own.
#![cfg(feature = "compiler")]
use osaiku_ui::{
    compiler::compile,
    layout::Layout,
    symbol,
    text_model::{self, Model, Text},
    text_size::{self, length, LEVELS},
    Document,
};

struct Nothing;
impl Model for Nothing {
    fn text(&self, _: u32, _: &mut Text) -> std::fmt::Result {
        Err(std::fmt::Error)
    }
    fn flag(&self, _: u32) -> Option<bool> {
        None
    }
}

/// All of a view becomes narrow at one width, which grows with the text, also what
/// keeps its own size. A window that keeps its size keeps that width too.
#[test]
fn a_view_becomes_narrow_at_one_width() {
    const HTML: &str =
        r#"<main id="root"><section id="grows"></section><section id="stays"></section></main>"#;
    const CSS: &str = "#grows { width: 100px; height: 40px; }
        #stays { text-size-adjust: none; width: 100px; height: 40px; }
        @media (max-width: 599px) { #grows { width: 50px; } #stays { width: 50px; } }";
    for (rule, whole) in [("", false), ("main { text-size-adjust: none; }", true)] {
        let template = compile(HTML, &format!("{rule}\n{CSS}")).unwrap();
        for level in LEVELS {
            text_size::select(level);
            let mut view = Box::new(Document::EMPTY);
            text_model::bind_into(&template, &Nothing, &mut view).unwrap();
            assert!(text_model::matches(&template, &view, &Nothing));
            let px = |pixels| if whole { pixels } else { length(pixels) };
            let wide = |id: &str, width: u32| {
                let layout = Layout::compute(&view, width, 600, &[0; 256]).unwrap();
                let nodes = &view.nodes[..usize::from(view.len)];
                let i = nodes.iter().position(|n| n.id == symbol(id)).unwrap();
                layout.nodes[i].bounds.width
            };
            let edge = px(600);
            for (window, size) in [(edge - 1, 50), (edge, 100)] {
                assert_eq!(wide("grows", window), px(size), "{level:?} {window}");
                assert_eq!(wide("stays", window), size, "{level:?} {window}");
            }
        }
    }
}
