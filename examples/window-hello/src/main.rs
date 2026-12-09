#![no_std]
#![no_main]

use osaiku_runtime::{hosted, process_exit};
use osaiku_window_hello::Counter;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    #[cfg(feature = "surfaces")]
    hosted::run_with_surfaces::<Counter>();
    #[cfg(not(feature = "surfaces"))]
    hosted::run::<Counter>()
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    process_exit(30)
}
