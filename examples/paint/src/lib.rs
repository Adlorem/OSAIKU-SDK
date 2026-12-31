//! SDK Paint: a small editor that shows how the parts of an application fit
//! together. `docs/writing-applications.md` goes through it.
//!
//! The window thread has [`Paint`] and only what a frame needs. The drawing
//! belongs to one worker, the safety copy to another. Values travel between them,
//! so no two threads ever hold the same one.
//!
//! What knows nothing of a drawing comes from `osaiku-program`: the workers, the files,
//! the safety copy, the picture that changes and the view with menus.
#![cfg_attr(target_os = "none", no_std)]
extern crate alloc;

mod app;
mod engine;
mod icons;
mod painting;
pub use app::Paint;

// The desktop shows the name of the application, the program does not.
#[allow(dead_code)]
mod messages {
    include!(concat!(env!("OUT_DIR"), "/messages.rs"));
}
