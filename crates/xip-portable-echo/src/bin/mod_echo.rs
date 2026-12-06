#![no_std]
#![no_main]

extern crate xip_portable_echo;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    xip_abi::heap::module_panic(info)
}
