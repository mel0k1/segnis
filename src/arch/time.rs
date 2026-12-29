use core::hint::spin_loop;
use core::sync::atomic::{AtomicU64, Ordering};

pub const TICK_HZ: u64 = 100;

static TICKS: AtomicU64 = AtomicU64::new(0);

pub fn tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

pub fn sleep_ticks(count: u64) {
    let start = ticks();
    while ticks() - start < count {
        spin_loop();
    }
}
