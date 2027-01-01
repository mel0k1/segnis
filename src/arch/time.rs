use core::hint::spin_loop;
use core::sync::atomic::{AtomicI64, AtomicU64, Ordering};

pub const TICK_HZ: u64 = 100;

static TICKS: AtomicU64 = AtomicU64::new(0);
static TSC_HZ: AtomicU64 = AtomicU64::new(0);
static TSC_BASE: AtomicU64 = AtomicU64::new(0);
static EPOCH_SEC: AtomicI64 = AtomicI64::new(0);

pub fn tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

static RAND_STATE: AtomicU64 = AtomicU64::new(0);

pub fn rand_u64() -> u64 {
    let mut state = RAND_STATE.load(Ordering::Relaxed);
    if state == 0 {
        state = (rdtsc() << 24) ^ (ticks() << 8) ^ 0x9E37_79B9_7F4A_7C15 | 1;
    }
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    RAND_STATE.store(state, Ordering::Relaxed);
    state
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

pub fn rdtsc() -> u64 {
    let mut low: u32;
    let mut high: u32;
    unsafe {
        core::arch::asm!("rdtsc", out("rax") low, out("rdx") high, options(nomem, nostack));
    }
    ((high as u64) << 32) | low as u64
}

pub fn tsc_hz() -> u64 {
    TSC_HZ.load(Ordering::Relaxed)
}

pub fn set_tsc_hz(hz: u64) {
    TSC_BASE.store(rdtsc(), Ordering::Relaxed);
    TSC_HZ.store(hz, Ordering::Relaxed);
}

pub fn set_epoch(seconds: i64) {
    EPOCH_SEC.store(seconds, Ordering::Relaxed);
}

pub fn mono_ns() -> u64 {
    let hz = TSC_HZ.load(Ordering::Relaxed);
    if hz == 0 {
        return ticks() * 10_000_000;
    }
    let delta = rdtsc().wrapping_sub(TSC_BASE.load(Ordering::Relaxed));
    ((delta as u128 * 1_000_000_000u128) / hz as u128) as u64
}

pub fn realtime_ns() -> u128 {
    EPOCH_SEC.load(Ordering::Relaxed) as u128 * 1_000_000_000u128 + mono_ns() as u128
}

pub fn epoch_seconds() -> i64 {
    (realtime_ns() / 1_000_000_000u128) as i64
}

pub fn wait_until_ns(target: u64) {
    while mono_ns() < target {
        spin_loop();
    }
}

pub fn nanosleep_ns(duration: u64) {
    let target = mono_ns().saturating_add(duration);
    wait_until_ns(target);
}
