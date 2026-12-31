#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

//! Initial native runtime boundary, with no OS-source or allocator dependency.
//! Safe native operations exist only on the freestanding x86_64 target. In a
//! build for the developer's computer, `host` answers what a window needs.
pub mod abi;
pub mod accounts;
pub mod agent;
pub mod appearance;
pub mod application;
pub mod assistant;
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
pub mod audio;
pub mod bcs;
pub mod clipboard;
pub mod compat;
pub mod context;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub mod desktop;
pub mod directory_summary;
pub mod file_broker;
pub mod file_browser;
pub mod file_manager;
pub mod files;
pub mod fonts;
pub mod gpu_3d;
pub mod gpu_cards;
pub mod gpu_client;
pub mod gpu_compositor;
pub mod gpu_copy;
pub mod gpu_frames;
pub mod gpu_painter;
pub mod gpu_timing;
pub mod graphics;
pub mod hosted;
pub mod image_buffer;
pub mod ipc;
pub mod language;
pub mod launch;
pub mod lifecycle;
pub mod media;
pub mod metrics;
pub mod model_manager;
pub mod model_slot;
pub mod native_library;
pub mod network;
pub mod note;
pub mod notifications;
pub mod packages;
pub mod partitions;
pub mod reply_slot;
pub mod text_line;
pub mod text_size;
pub mod threads;
pub mod wifi;
pub use osaiku_package::compatibility as package_compatibility;
pub mod packaged;
pub mod private_data;
pub mod private_memory;
pub mod process;
pub mod questions;
#[cfg(target_arch = "x86_64")]
pub mod raw;
pub mod remote_work;
pub mod report;
pub mod session;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub mod status_client;
pub mod status_snapshot;
pub mod surface;
pub mod window;
pub mod window_buffer;
pub mod window_status;

#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub mod host;
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub use host::{log_write, monotonic_ms};
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod native;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub use native::*;

pub mod address;
pub mod devices;
pub mod keyboard;
pub mod opens;
pub mod order;
pub mod package_service;

pub mod desktop_size;
pub mod picker;
pub mod pointer;
pub mod temperature;
pub mod unsaved;
pub mod wall_clock;

pub use osaiku_gpu_runtime::measurement;
