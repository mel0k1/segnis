use alloc::vec::Vec;
use spin::Mutex;

use crate::arch::time;

pub struct TimerEntry {
    pub clockid: u64,
    pub interval_ns: u64,
    pub expiry_ns: u64,
}

static TIMERS: Mutex<Vec<TimerEntry>> = Mutex::new(Vec::new());

pub fn create(clockid: u64) -> usize {
    let mut timers = TIMERS.lock();
    timers.push(TimerEntry {
        clockid,
        interval_ns: 0,
        expiry_ns: 0,
    });
    timers.len() - 1
}

fn update(id: usize, f: impl FnOnce(&mut TimerEntry)) -> bool {
    let mut timers = TIMERS.lock();
    let Some(entry) = timers.get_mut(id) else {
        return false;
    };
    f(entry);
    true
}

pub fn settime(id: usize, interval_ns: u64, value_ns: u64) -> Option<(u64, u64)> {
    let old = gettime(id)?;
    update(id, |entry| {
        if value_ns == 0 {
            entry.expiry_ns = 0;
            entry.interval_ns = 0;
        } else {
            entry.expiry_ns = time::mono_ns().saturating_add(value_ns);
            entry.interval_ns = interval_ns;
        }
    });
    Some(old)
}

pub fn gettime(id: usize) -> Option<(u64, u64)> {
    let timers = TIMERS.lock();
    let entry = timers.get(id)?;
    let now = time::mono_ns();
    if entry.expiry_ns == 0 {
        return Some((0, 0));
    }
    let remaining = entry.expiry_ns.saturating_sub(now);
    Some((entry.interval_ns, remaining))
}

pub fn read(id: usize, buf: &mut [u8]) -> i64 {
    let Some((interval, _)) = gettime(id) else {
        return -9;
    };
    let Some(expiry) = expiry_of(id) else {
        return -9;
    };
    if expiry == 0 {
        return -11;
    }
    let now = time::mono_ns();
    let mut expired: u64 = if now >= expiry {
        let over = now - expiry;
        if interval == 0 {
            1
        } else {
            1 + over / interval
        }
    } else {
        0
    };
    if expired == 0 {
        time::wait_until_ns(expiry);
        expired = if interval == 0 {
            1
        } else {
            1 + (time::mono_ns() - expiry) / interval
        };
    }
    update(id, |entry| {
        if entry.interval_ns == 0 {
            entry.expiry_ns = 0;
        } else {
            entry.expiry_ns = entry
                .expiry_ns
                .saturating_add(entry.interval_ns * expired.max(1));
        }
    });
    if buf.len() < 8 {
        return -22;
    }
    buf[..8].copy_from_slice(&expired.to_le_bytes());
    8
}

fn expiry_of(id: usize) -> Option<u64> {
    let timers = TIMERS.lock();
    Some(timers.get(id)?.expiry_ns)
}

pub fn close(id: usize) {
    update(id, |entry| {
        entry.expiry_ns = 0;
        entry.interval_ns = 0;
    });
}
