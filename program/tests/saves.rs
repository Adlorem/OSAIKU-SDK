//! A whole save through `Files`, with a person who picks the place.
use osaiku_program::files::{Done, Files};
use osaiku_runtime::{hosted::WindowApplication, packaged::PackagedView, picker::CAPACITY};
use osaiku_testkit::Desk;
use osaiku_ui::{
    input::{Event, ACTIVATE},
    symbol, Bindings, Error, Identity, Value,
};

struct Nothing;
impl Bindings for Nothing {
    fn get(&self, _: u32) -> Option<Value<'_>> {
        None
    }
}
struct Notes {
    files: Files,
    text: Vec<u8>,
    done: Vec<Done>,
}
impl WindowApplication for Notes {
    fn new() -> Self {
        Self {
            files: Files::new(1 << 20, "note.txt"),
            text: vec![7; CAPACITY * 300 + 5],
            done: Vec::new(),
        }
    }
    fn event(&mut self, event: &Event) -> bool {
        if event.kind != ACTIVATE {
            return false;
        }
        self.files.save_as("note.txt", self.text.clone());
        true
    }
    fn submitted(&mut self, window: Identity) {
        self.files.window(window);
    }
    fn poll_interval_us(&self) -> Option<u64> {
        self.files.interval_us()
    }
    fn poll(&mut self) -> bool {
        let now = osaiku_runtime::monotonic_ms().unwrap();
        self.done.extend(self.files.poll(now));
        false
    }
    fn render(&mut self, bytes: &mut [u8]) -> Result<usize, Error> {
        static VIEW: PackagedView = PackagedView::new();
        let markup = r#"<main id="root"><button id="save" action="save">Save</button></main>"#;
        let mut wire = vec![0; osaiku_ui::MAX_WIRE];
        let document = osaiku_ui::compiler::compile(markup, "").unwrap();
        let length = document.encode(&mut wire).unwrap();
        VIEW.encode(&wire[..length], &Nothing, 0, bytes)
    }
    fn prepare_shutdown(&mut self) -> bool {
        true
    }
}

#[test]
fn a_file_for_a_stick_is_saved_when_the_system_has_read_it_back() {
    let mut desk = Desk::<Notes>::open(320, 200);
    for on_usb in [false, true] {
        desk.click("save");
        match on_usb {
            true => desk.save_on_usb("copy.txt"),
            false => desk.save_as("copy.txt"),
        }
        desk.advance(2_000);
        let text = desk.app().text.clone();
        assert!(desk.computer().file("copy.txt") == Some(text));
        let done = desk.app().done.pop();
        let Some(Done::Saved { name, scope }) = done else {
            panic!("{done:?}");
        };
        assert_eq!(name, "copy.txt");
        desk.app().files.release(scope);
        desk.app().text.push(8);
    }
}
