//! The program for the system. Everything else is in the library.
#![no_std]
#![no_main]
use core::fmt::Write;
use osaiku_runtime::{hosted, log_write, process_exit};
use osaiku_ui::text_model::Text;

#[global_allocator]
static HEAP: osaiku_heap::Heap = osaiku_heap::Heap::new();

#[no_mangle]
pub extern "C" fn _start() -> ! {
    hosted::run::<osaiku_orbit::Orbit>()
}

/// Nobody sees a panic but whoever reads the log.
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let mut line = Text::EMPTY;
    let _ = writeln!(line, "sdk-orbit: {info}");
    log_write(line.as_str());
    process_exit(30)
}
