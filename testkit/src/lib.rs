//! Runs the window of an application on the developer's computer, without
//! OSAIKU: in a test, or to draw a picture of it.
//!
//! The application is the same code as in the system. [`Desk`] stands in for the
//! desktop: it lays the view out, finds what a press hits, calls the
//! [`WindowApplication`](osaiku_runtime::hosted::WindowApplication) as the
//! runtime does, runs its workers and draws the frame. [`Computer`] stands in
//! for the rest: files and the person's choices, private data, the clock, the
//! log. The clock moves only when a test says so, so every run is the same.
//!
//! ```
//! use osaiku_runtime::{hosted::WindowApplication, packaged::PackagedView};
//! use osaiku_testkit::Desk;
//! use osaiku_ui::{input::{Event, ACTIVATE}, symbol, Bindings, Error, Value};
//!
//! # fn view() -> Vec<u8> {
//! #     let markup = r#"<main id="root">
//! #         <p id="count" bind:text="count">0</p>
//! #         <button id="more" action="more">More</button>
//! #     </main>"#;
//! #     let mut wire = vec![0; osaiku_ui::MAX_WIRE];
//! #     let document = osaiku_ui::compiler::compile(markup, "").unwrap();
//! #     let length = document.encode(&mut wire).unwrap();
//! #     wire.truncate(length);
//! #     wire
//! # }
//! struct Count(String);
//! impl Bindings for Count {
//!     fn get(&self, name: u32) -> Option<Value<'_>> {
//!         (name == symbol("count")).then_some(Value::Text(&self.0))
//!     }
//! }
//! struct Counter(u32);
//! impl WindowApplication for Counter {
//!     fn new() -> Self {
//!         Self(0)
//!     }
//!     fn event(&mut self, event: &Event) -> bool {
//!         let more = event.kind == ACTIVATE && event.action == symbol("more");
//!         self.0 += u32::from(more);
//!         more
//!     }
//!     fn render(&mut self, bytes: &mut [u8]) -> Result<usize, Error> {
//!         static VIEW: PackagedView = PackagedView::new();
//!         VIEW.encode(&view(), &Count(self.0.to_string()), 0, bytes)
//!     }
//!     fn prepare_shutdown(&mut self) -> bool {
//!         true
//!     }
//! }
//!
//! let mut desk = Desk::<Counter>::open(320, 200);
//! desk.click("more");
//! desk.click("more");
//! assert_eq!(desk.text("count"), "2");
//! let picture = desk.picture();
//! assert_eq!((picture.width, picture.height), (320, 200));
//! // picture.save("target/counter.png") writes what a person would see.
//! ```
//!
//! For allocation failures install [Metered] as the global allocator in your
//! test binary. [Computer::for_package] sets the budget. [Computer::memory]
//! reports usage. [Computer::expect_network] replays a service exchange.
//! The kit does not measure native speed, stacks, memory pressure outside the
//! process or GPU drawing. Run cargo test --release for worker stack coverage.
mod computer;
mod services;
pub use osaiku_runtime::host::memory::{Memory, Metered, Usage};
pub use services::Exchange;
mod desk;
mod font;
mod language;
mod picture;
pub use computer::{Asked, Computer, Running};
pub use desk::Desk;
pub use font::font;
pub use language::translation;
pub use picture::Picture;
