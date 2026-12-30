//! SDK Paint: a small editor that shows how the parts of an application fit
//! together. `docs/writing-applications.md` goes through it.
//!
//! The window thread has [`Paint`] and only what a frame needs. The drawing
//! belongs to one worker, the safety copy to another. Values travel between them,
//! so no two threads ever hold the same one.
//!
//! These modules know nothing of a drawing. Copy them into your application:
//!
//! - `worker`: give a value to a thread and get it back,
//! - `pictures`: pictures that change while the window is open,
//! - `files`: open and save what the person chooses in Files,
//! - `safety`: a value in the private data that survives the end of the process,
//! - `view`: a view with menus.
#![cfg_attr(target_os = "none", no_std)]
extern crate alloc;

mod app;
mod engine;
mod files;
mod icons;
mod painting;
mod pictures;
mod safety;
mod view;
mod worker;
pub use app::Paint;

// The desktop shows the name of the application, the program does not.
#[allow(dead_code)]
mod messages {
    include!(concat!(env!("OUT_DIR"), "/messages.rs"));
}
