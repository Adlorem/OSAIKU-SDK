#![no_std]
#![no_main]

#[no_mangle]
pub extern "C" fn _start() -> ! {
    osaiku_runtime::hosted::run::<vramtest::App>()
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    osaiku_runtime::process_exit(30)
}
