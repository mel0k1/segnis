use alloc::vec::Vec;
use spin::Mutex;

use crate::task;

pub const EPOLLIN: u32 = 0x1;
pub const EPOLLOUT: u32 = 0x4;
pub const EPOLLERR: u32 = 0x8;
pub const EPOLLHUP: u32 = 0x10;

pub struct Epoll {
    pub entries: Vec<(u64, u32, u64)>,
}

static EPOLLS: Mutex<Vec<Epoll>> = Mutex::new(Vec::new());
#[allow(dead_code)]
pub static EPOLL_WQ: task::WaitQueue = task::WaitQueue::new();

pub fn create() -> usize {
    let mut epolls = EPOLLS.lock();
    epolls.push(Epoll {
        entries: Vec::new(),
    });
    epolls.len() - 1
}

pub fn ctl(id: usize, op: u64, fd: u64, events: u32, data: u64) -> i64 {
    const EINVAL: i64 = -22;
    const ENOENT: i64 = -2;
    let mut epolls = EPOLLS.lock();
    let Some(epoll) = epolls.get_mut(id) else {
        return EINVAL;
    };
    match op {
        1 => {
            if epoll.entries.iter().any(|entry| entry.0 == fd) {
                return -17;
            }
            epoll.entries.push((fd, events, data));
            0
        }
        2 => {
            let Some(entry) = epoll.entries.iter_mut().find(|entry| entry.0 == fd) else {
                return ENOENT;
            };
            entry.1 = events;
            entry.2 = data;
            0
        }
        3 => {
            let before = epoll.entries.len();
            epoll.entries.retain(|entry| entry.0 != fd);
            if epoll.entries.len() == before {
                return ENOENT;
            }
            0
        }
        _ => EINVAL,
    }
}

pub fn readiness(handle: usize, fd: u64) -> u32 {
    use crate::fs::vfs::FileSource;
    let Some(source) = crate::process::fd_source(handle, fd) else {
        return EPOLLERR;
    };
    match source {
        FileSource::PipeRead(id) => {
            let mut mask = 0;
            if crate::fs::pipe::has_data(id) {
                mask |= EPOLLIN;
            }
            if !crate::fs::pipe::writer_open(id) {
                mask |= EPOLLIN | EPOLLHUP;
            }
            mask
        }
        FileSource::PipeWrite(id) => {
            let mut mask = 0;
            if crate::fs::pipe::has_space(id) {
                mask |= EPOLLOUT;
            }
            if !crate::fs::pipe::reader_open(id) {
                mask |= EPOLLERR;
            }
            mask
        }
        FileSource::Timer(id) => {
            let Some((_, remaining)) = crate::fs::timerfd::gettime(id) else {
                return EPOLLERR;
            };
            if remaining == 0 { EPOLLIN } else { 0 }
        }
        FileSource::Udp(handle) => crate::net::udp_readiness(handle),
        FileSource::Tty => {
            if crate::tty::has_input() {
                EPOLLIN
            } else {
                0
            }
        }
        _ => EPOLLIN | EPOLLOUT,
    }
}

pub fn wait(id: usize, handle: usize, buf: u64, max: u64, timeout_ms: i64) -> i64 {
    const EINVAL: i64 = -22;
    let deadline_tick = if timeout_ms < 0 {
        u64::MAX
    } else {
        crate::arch::time::ticks() + (timeout_ms as u64) / 10 + 1
    };
    loop {
        let mut ready: Vec<(u32, u64)> = Vec::new();
        {
            let epolls = EPOLLS.lock();
            let Some(epoll) = epolls.get(id) else {
                return EINVAL;
            };
            for (fd, want, data) in &epoll.entries {
                let mask = readiness(handle, *fd) & *want;
                if mask != 0 {
                    ready.push((mask, *data));
                }
            }
        }
        if !ready.is_empty() {
            let count = ready.len().min(max as usize);
            for (index, (mask, _data)) in ready[..count].iter().enumerate() {
                write_ev(buf + index as u64 * 16, *mask);
            }
            return count as i64;
        }
        if timeout_ms == 0 || crate::arch::time::ticks() >= deadline_tick {
            return 0;
        }
        crate::arch::time::sleep_ticks(1);
    }
}

fn write_ev(ptr: u64, mask: u32) {
    unsafe {
        (ptr as *mut u32).write_volatile(mask);
        ((ptr + 8) as *mut u64).write_volatile(0);
    }
}
