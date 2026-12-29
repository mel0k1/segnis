use log::debug;
use x86_64::instructions::port::Port;

pub fn handle() {
    let mut data = Port::new(0x60u16);
    let scancode: u8 = unsafe { data.read() };
    if scancode < 0x80 {
        debug!("scancode {:#04x}", scancode);
    }
}
