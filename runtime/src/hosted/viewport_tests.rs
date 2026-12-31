use super::*;

struct App {
    size: (u32, u32),
}
impl WindowApplication for App {
    fn new() -> Self {
        Self { size: (0, 0) }
    }
    fn event(&mut self, _: &osaiku_ui::input::Event) -> bool {
        false
    }
    fn render(&mut self, _: &mut [u8]) -> Result<usize, osaiku_ui::Error> {
        Ok(7)
    }
    fn render_for_viewport(
        &mut self,
        w: u32,
        h: u32,
        bytes: &mut [u8],
    ) -> Result<usize, osaiku_ui::Error> {
        let _ = bytes;
        self.size = (w, h);
        Ok(9)
    }
    fn prepare_shutdown(&mut self) -> bool {
        true
    }
}

#[test]
fn offered_viewport_excludes_title_and_tracks_each_frame_resize() {
    let mut app = App::new();
    let mut bytes = [0; 16];
    let mut language = crate::language::EN;
    for (w, h, title) in [(640, 480, 32), (1000, 700, 40), (800, 600, 0)] {
        let mut offer = crate::surface::FrameOffer::default();
        offer.geometry.window_width = w;
        offer.geometry.window_height = h;
        offer.geometry.content = osaiku_ui::surface::Rect {
            x: 0,
            y: title,
            width: w,
            height: h - title,
        };
        assert_eq!(
            render_offered(&mut app, &offer, &mut language, &mut bytes),
            Ok(9)
        );
        assert_eq!(app.size, (w, h - title));
    }
}

struct Legacy;
impl WindowApplication for Legacy {
    fn new() -> Self {
        Self
    }
    fn event(&mut self, _: &osaiku_ui::input::Event) -> bool {
        false
    }
    fn render(&mut self, _: &mut [u8]) -> Result<usize, osaiku_ui::Error> {
        Ok(7)
    }
    fn prepare_shutdown(&mut self) -> bool {
        true
    }
}

#[test]
fn existing_apps_can_keep_their_recipe_rendering() {
    let mut app = Legacy::new();
    assert_eq!(
        render_offered(
            &mut app,
            &crate::surface::FrameOffer::default(),
            &mut crate::language::current(),
            &mut [0; 16]
        ),
        Ok(7)
    );
}

#[test]
fn language_notification_precedes_render_and_runs_once_per_change() {
    use crate::language::{current, Tag, EN};
    use osaiku_ui::language::{
        pack::{register, Builder, Pack},
        select, Message,
    };

    const OPEN: Message = Message::keyed(7, "Open");

    struct Cached {
        label: &'static str,
        changes: usize,
    }
    impl WindowApplication for Cached {
        fn new() -> Self {
            Self {
                label: OPEN.text(),
                changes: 0,
            }
        }
        fn language_changed(&mut self, tag: u64) {
            assert_eq!(current(), tag);
            self.changes += 1;
            self.label = OPEN.for_tag(tag);
        }
        fn render(&mut self, out: &mut [u8]) -> Result<usize, osaiku_ui::Error> {
            let bytes = self.label.as_bytes();
            out[..bytes.len()].copy_from_slice(bytes);
            Ok(bytes.len())
        }
        fn event(&mut self, _: &osaiku_ui::input::Event) -> bool {
            false
        }
        fn prepare_shutdown(&mut self) -> bool {
            true
        }
    }
    let mut bytes = [0; 256];
    let mut texts = Builder::new(&mut bytes, Tag::parse("pl").unwrap(), 1).unwrap();
    texts.push(7, "Open", "Otwórz").unwrap();
    extern crate std;
    let bytes = std::vec::Vec::from(texts.finish().unwrap()).leak();
    let pack = Pack::parse(bytes).unwrap();
    assert!(register(pack.handle, || pack));
    let polish = pack.handle;
    select(polish);
    let mut tag = crate::language::refresh();
    let mut app = Cached::new();
    let frame = crate::surface::FrameOffer::default();
    let mut out = [0; 16];
    for (language, expected, changes) in [
        (polish, "Otwórz", 0),
        (EN, "Open", 1),
        (EN, "Open", 1),
        (polish, "Otwórz", 2),
    ] {
        select(language);
        let len = render_offered(&mut app, &frame, &mut tag, &mut out).unwrap();
        assert_eq!(&out[..len], expected.as_bytes());
        assert_eq!(app.changes, changes);
    }
    select(EN);
}
