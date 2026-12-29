use x86_64::instructions::port::Port;

use crate::arch::time::TICK_HZ;

const BASE_HZ: u32 = 1_193_182;

pub fn init() {
    let divider = (BASE_HZ / TICK_HZ as u32) as u16;
    unsafe {
        let mut cmd = Port::new(0x43u16);
        cmd.write(0x36u8);
        let mut data = Port::new(0x40u16);
        data.write((divider & 0xff) as u8);
        data.write((divider >> 8) as u8);
    }
}
