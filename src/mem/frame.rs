use core::sync::atomic::{AtomicU64, Ordering};

use limine::memmap;
use log::info;
use spin::Mutex;
use x86_64::PhysAddr;
use x86_64::instructions::interrupts;
use x86_64::structures::paging::{FrameAllocator, PhysFrame, Size4KiB};

const FRAME_BYTES: u64 = 4096;
const MAX_REGIONS: usize = 32;
const MAX_FREE: usize = 4096;

pub struct Adapter;

unsafe impl FrameAllocator<Size4KiB> for Adapter {
    fn allocate_frame(&mut self) -> Option<PhysFrame<Size4KiB>> {
        alloc()
    }
}

#[derive(Clone, Copy)]
struct Region {
    base: u64,
    end: u64,
}

impl Region {
    const fn empty() -> Self {
        Self { base: 0, end: 0 }
    }
}

struct State {
    regions: [Region; MAX_REGIONS],
    count: usize,
    region: usize,
    cursor: u64,
    free: [u64; MAX_FREE],
    free_count: usize,
}

static STATE: Mutex<State> = Mutex::new(State {
    regions: [Region::empty(); MAX_REGIONS],
    count: 0,
    region: 0,
    cursor: 0,
    free: [0; MAX_FREE],
    free_count: 0,
});

static TOTAL_FRAMES: AtomicU64 = AtomicU64::new(0);
static USED_FRAMES: AtomicU64 = AtomicU64::new(0);

pub fn init(entries: &[&memmap::Entry]) {
    let mut state = STATE.lock();
    for entry in entries {
        if entry.type_ != memmap::MEMMAP_USABLE {
            continue;
        }
        if state.count >= MAX_REGIONS {
            break;
        }
        let base = (entry.base + FRAME_BYTES - 1) & !(FRAME_BYTES - 1);
        let end = entry.base.saturating_add(entry.length) & !(FRAME_BYTES - 1);
        if end <= base {
            continue;
        }
        let index = state.count;
        state.regions[index] = Region { base, end };
        state.count += 1;
        TOTAL_FRAMES.fetch_add((end - base) / FRAME_BYTES, Ordering::Relaxed);
    }
    for i in 1..state.count {
        let key = state.regions[i];
        let mut j = i;
        while j > 0 && state.regions[j - 1].base > key.base {
            state.regions[j] = state.regions[j - 1];
            j -= 1;
        }
        state.regions[j] = key;
    }
    if state.count > 0 {
        state.cursor = state.regions[0].base;
    }
    let total = TOTAL_FRAMES.load(Ordering::Relaxed);
    info!("frames: {} usable, {} MiB", total, total * 4 / 1024);
}

const CACHE_SIZE: usize = 16;

struct FrameCache {
    frames: [u64; CACHE_SIZE],
    count: usize,
}

impl FrameCache {
    const fn new() -> Self {
        Self {
            frames: [0; CACHE_SIZE],
            count: 0,
        }
    }
}

static CACHES: [Mutex<FrameCache>; 8] = [const { Mutex::new(FrameCache::new()) }; 8];

fn local_cache() -> Option<&'static Mutex<FrameCache>> {
    let cpu = crate::arch::percpu::current();
    if cpu.kernel_stack.is_null() {
        return None;
    }
    Some(&CACHES[cpu.id])
}

pub fn alloc() -> Option<PhysFrame<Size4KiB>> {
    if let Some(cache) = local_cache() {
        let mut guard = cache.lock();
        if guard.count > 0 {
            guard.count -= 1;
            let address = guard.frames[guard.count];
            USED_FRAMES.fetch_add(1, Ordering::Relaxed);
            return PhysFrame::from_start_address(PhysAddr::new(address)).ok();
        }
        drop(guard);
        let mut filled: [u64; CACHE_SIZE] = [0; CACHE_SIZE];
        let mut count = 0usize;
        {
            let mut state = STATE.lock();
            while count < CACHE_SIZE {
                let Some(frame) = take_frame(&mut state) else {
                    break;
                };
                filled[count] = frame;
                count += 1;
            }
        }
        if count == 0 {
            return None;
        }
        USED_FRAMES.fetch_add(count as u64, Ordering::Relaxed);
        let mut guard = cache.lock();
        for frame in &filled[1..count] {
            let slot = guard.count;
            guard.frames[slot] = *frame;
            guard.count = slot + 1;
        }
        return PhysFrame::from_start_address(PhysAddr::new(filled[0])).ok();
    }
    alloc_global()
}

fn take_frame(state: &mut State) -> Option<u64> {
    if state.free_count > 0 {
        state.free_count -= 1;
        return Some(state.free[state.free_count]);
    }
    while state.region < state.count {
        let region = state.regions[state.region];
        if state.cursor + FRAME_BYTES <= region.end {
            let address = state.cursor;
            state.cursor += FRAME_BYTES;
            return Some(address);
        }
        state.region += 1;
        if state.region < state.count {
            state.cursor = state.regions[state.region].base;
        }
    }
    None
}

pub fn free(frame: PhysFrame<Size4KiB>) {
    if let Some(cache) = local_cache() {
        let mut guard = cache.lock();
        if guard.count < CACHE_SIZE {
            let slot = guard.count;
            guard.frames[slot] = frame.start_address().as_u64();
            guard.count = slot + 1;
            USED_FRAMES.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        drop(guard);
        let _ = guard;
    }
    free_global(frame)
}

pub fn alloc_global() -> Option<PhysFrame<Size4KiB>> {
    interrupts::without_interrupts(|| {
        let mut state = STATE.lock();
        if state.free_count > 0 {
            state.free_count -= 1;
            let address = state.free[state.free_count];
            USED_FRAMES.fetch_add(1, Ordering::Relaxed);
            return PhysFrame::from_start_address(PhysAddr::new(address)).ok();
        }
        while state.region < state.count {
            let region = state.regions[state.region];
            if state.cursor + FRAME_BYTES <= region.end {
                let address = state.cursor;
                state.cursor += FRAME_BYTES;
                USED_FRAMES.fetch_add(1, Ordering::Relaxed);
                return PhysFrame::from_start_address(PhysAddr::new(address)).ok();
            }
            state.region += 1;
            if state.region < state.count {
                state.cursor = state.regions[state.region].base;
            }
        }
        None
    })
}

pub fn alloc_contig(pages: usize) -> Option<PhysAddr> {
    interrupts::without_interrupts(|| {
        let mut state = STATE.lock();
        loop {
            let region = state.regions[state.region];
            if state.cursor + pages as u64 * FRAME_BYTES <= region.end {
                let address = state.cursor;
                state.cursor += pages as u64 * FRAME_BYTES;
                USED_FRAMES.fetch_add(pages as u64, Ordering::Relaxed);
                return Some(PhysAddr::new(address));
            }
            if state.region + 1 < state.count {
                state.region += 1;
                state.cursor = state.regions[state.region].base;
            } else {
                return None;
            }
        }
    })
}

fn free_global(frame: PhysFrame<Size4KiB>) {
    interrupts::without_interrupts(|| {
        let mut state = STATE.lock();
        if state.free_count < MAX_FREE {
            let index = state.free_count;
            state.free[index] = frame.start_address().as_u64();
            state.free_count += 1;
            USED_FRAMES.fetch_sub(1, Ordering::Relaxed);
        }
    })
}

pub fn total_frames() -> u64 {
    TOTAL_FRAMES.load(Ordering::Relaxed)
}

pub fn used_frames() -> u64 {
    USED_FRAMES.load(Ordering::Relaxed)
}
