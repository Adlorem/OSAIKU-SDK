#![no_std]

#[cfg(target_os = "none")]
mod window;
#[cfg(target_os = "none")]
pub use window::App;
#[cfg(any(test, target_os = "none"))]
mod transfer;
