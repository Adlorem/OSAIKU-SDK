//! What a program with documents needs besides its own work: files that the person
//! chooses, a safety copy, work in the background, and a view with menus, lists,
//! lines to write in and pictures that change. Every part stands alone.
//!
//! | Module | For |
//! | --- | --- |
//! | [`files`] | open and save through the Files window |
//! | [`safety`] | a copy of unsaved work, which survives the end of the process |
//! | [`clip`] | copy and paste text with its look, and pictures |
//! | [`worker`] | give a value to another thread and get it back |
//! | [`view`] | the markup with its values, long lists, menus and lines |
//! | [`field`] | a line that is being written in, with caret and selection |
//! | [`pictures`] | pictures that the program draws itself |
//! | [`text`] | a whole text in such a picture, with its lines and its caret |
//!
//! `examples/paint` uses all of it but `clip`, `field` and `text`.
#![cfg_attr(target_os = "none", no_std)]
extern crate alloc;

pub mod clip;
pub mod field;
pub mod files;
pub mod pictures;
pub mod safety;
pub mod text;
pub mod view;
pub mod worker;
