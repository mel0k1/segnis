use core::sync::atomic::{AtomicU64, Ordering};

use x86_64::instructions::port::Port;

const BASE_HZ: u32 = 1_193_182;
pub const TICK_HZ: u64 = 100;

static TICKS: AtomicU64 = AtomicU64::new(0);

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

pub fn tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

pub fn sleep_ticks(count: u64) {
    let start = ticks();
    while ticks() - start < count {
        core::hint::spin_loop();
    }
}
