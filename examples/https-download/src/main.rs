#![no_std]
#![no_main]
extern crate alloc;
mod download;
pub mod messages {
    include!(concat!(env!("OUT_DIR"), "/messages.rs"));
}

use alloc::boxed::Box;
use core::fmt::Write;
use download::Download;
use osaiku_runtime::{
    hosted::WindowApplication, log_write, monotonic_ms, packaged::PackagedView, process_exit,
};
use osaiku_ui::{input, symbol, text_model::Text, Bindings, Error, Value};

// The TLS library allocates.
#[global_allocator]
static HEAP: osaiku_heap::Heap = osaiku_heap::Heap::new();

const URL: &str = env!("OSAIKU_HTTPS_URL");
const ROOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/root.der"));
const TEMPLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/download.ui.bin"));
static VIEW: PackagedView = PackagedView::new();

struct App {
    work: Option<Box<Download>>,
    begin: u64,
    shown: u64,
    state: Text,
    digest: Text,
    focus: u32,
    accepted: [osaiku_ui::Identity; 2],
}
impl App {
    fn say(&mut self, message: osaiku_ui::language::Message, values: &[core::fmt::Arguments]) {
        self.state = Text::EMPTY;
        let _ = message.write(&mut self.state, values);
        let mut line = Text::EMPTY;
        let _ = writeln!(line, "https-download: {}", self.state.as_str());
        log_write(line.as_str());
    }
    fn begin(&mut self) {
        self.begin = monotonic_ms().unwrap_or(0);
        self.shown = self.begin;
        self.digest = Text::EMPTY;
        match Download::new(ROOT, URL) {
            Ok(work) => {
                self.work = Some(Box::new(work));
                self.say(messages::CONSENT, &[]);
            }
            Err(failure) => self.say(messages::FAILED, &[format_args!("{failure:?}")]),
        }
    }
}
impl WindowApplication for App {
    fn new() -> Self {
        let mut app = Self {
            work: None,
            begin: 0,
            shown: 0,
            state: Text::EMPTY,
            digest: Text::EMPTY,
            focus: 0,
            accepted: [osaiku_ui::Action::EMPTY.target; 2],
        };
        app.say(messages::READY, &[]);
        app
    }
    fn poll(&mut self) -> bool {
        let Some(work) = &mut self.work else {
            return false;
        };
        let start = monotonic_ms().unwrap_or(0);
        let mut now = start;
        // The window answers between two turns.
        while now < start + 10 {
            match work.advance(now) {
                Ok(None) => break,
                Ok(Some(false)) => {}
                Ok(Some(true)) => {
                    for byte in work.digest() {
                        let _ = write!(self.digest, "{byte:02x}");
                    }
                    let (bytes, taken) = (work.received, now - self.begin);
                    self.work = None;
                    self.say(
                        messages::DONE,
                        &[format_args!("{bytes}"), format_args!("{taken}")],
                    );
                    log_write(self.digest.as_str());
                    log_write("\n");
                    return true;
                }
                Err(failure) => {
                    self.work = None;
                    self.say(messages::FAILED, &[format_args!("{failure:?}")]);
                    return true;
                }
            }
            now = monotonic_ms().unwrap_or(u64::MAX);
        }
        if now < self.shown + 500 || work.waits_for_consent() {
            return false;
        }
        self.shown = now;
        let (received, total) = (work.received / 1024, work.total / 1024);
        self.say(
            messages::PROGRESS,
            &[format_args!("{received}"), format_args!("{total}")],
        );
        true
    }
    fn poll_interval_us(&self) -> Option<u64> {
        self.work.as_ref().map(|_| 1_000)
    }
    fn submitted(&mut self, identity: osaiku_ui::Identity) {
        self.accepted = [identity, self.accepted[0]];
    }
    fn event(&mut self, event: &input::Event) -> bool {
        if event.target.owner == 0 || !self.accepted.contains(&event.target) {
            return false;
        }
        if event.kind == input::FOCUS {
            self.focus = event.element;
            return true;
        }
        if event.kind != input::ACTIVATE || event.action != symbol("start") || self.work.is_some() {
            return false;
        }
        self.begin();
        true
    }
    fn render(&mut self, output: &mut [u8]) -> Result<usize, Error> {
        VIEW.encode(
            TEMPLATE,
            &messages::DOMAIN.localized(&*self),
            self.focus,
            output,
        )
    }
    fn closing(&mut self) {
        self.work = None;
    }
    fn prepare_shutdown(&mut self) -> bool {
        true
    }
}
impl Bindings for App {
    fn get(&self, name: u32) -> Option<Value<'_>> {
        match name {
            n if n == symbol("address") => Some(Value::Text(URL)),
            n if n == symbol("state") => Some(Value::Text(self.state.as_str())),
            n if n == symbol("digest") => Some(Value::Text(self.digest.as_str())),
            n if n == symbol("busy") => Some(Value::Bool(self.work.is_some())),
            _ => None,
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    osaiku_runtime::hosted::run::<App>()
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let mut line = Text::EMPTY;
    let _ = writeln!(line, "https-download: {info}");
    log_write(line.as_str());
    process_exit(30)
}
