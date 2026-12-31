use alloc::vec::Vec;
use spin::Mutex;

const BLOCK: usize = 1024;
const MAX_ENTRIES: usize = 256;

struct Entry {
    block: u32,
    data: [u8; BLOCK],
    dirty: bool,
}

struct DiskCache {
    entries: Vec<Entry>,
}

impl DiskCache {
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

static CACHES: Mutex<Vec<DiskCache>> = Mutex::new(Vec::new());

fn raw_read(disk: usize, block: u32, out: &mut [u8; BLOCK]) -> bool {
    let base = block as u64 * 2;
    let mut first = [0u8; 512];
    let mut second = [0u8; 512];
    if !crate::arch::pci::read_sector(disk, base, &mut first)
        || !crate::arch::pci::read_sector(disk, base + 1, &mut second)
    {
        return false;
    }
    out[..512].copy_from_slice(&first);
    out[512..].copy_from_slice(&second);
    true
}

fn raw_write(disk: usize, block: u32, data: &[u8; BLOCK]) -> bool {
    let base = block as u64 * 2;
    let mut first = [0u8; 512];
    let mut second = [0u8; 512];
    first.copy_from_slice(&data[..512]);
    second.copy_from_slice(&data[512..]);
    crate::arch::pci::write_sector(disk, base, &first)
        && crate::arch::pci::write_sector(disk, base + 1, &second)
}

pub fn read_block(disk: usize, block: u32, out: &mut [u8; BLOCK]) -> bool {
    let mut caches = CACHES.lock();
    while caches.len() <= disk {
        caches.push(DiskCache::new());
    }
    let cache = &mut caches[disk];
    if let Some(entry) = cache.entries.iter().find(|entry| entry.block == block) {
        out.copy_from_slice(&entry.data);
        return true;
    }
    if !raw_read(disk, block, out) {
        return false;
    }
    if cache.entries.len() >= MAX_ENTRIES {
        for entry in cache.entries.iter_mut() {
            if entry.dirty {
                raw_write(disk, entry.block, &entry.data);
            }
        }
        cache.entries.clear();
    }
    cache.entries.push(Entry {
        block,
        data: *out,
        dirty: false,
    });
    true
}

pub fn write_block(disk: usize, block: u32, buf: &[u8; BLOCK]) -> bool {
    let mut caches = CACHES.lock();
    while caches.len() <= disk {
        caches.push(DiskCache::new());
    }
    let cache = &mut caches[disk];
    if let Some(entry) = cache.entries.iter_mut().find(|entry| entry.block == block) {
        entry.data.copy_from_slice(buf);
        entry.dirty = true;
        return true;
    }
    if cache.entries.len() >= MAX_ENTRIES {
        for entry in cache.entries.iter_mut() {
            if entry.dirty {
                raw_write(disk, entry.block, &entry.data);
            }
        }
        cache.entries.clear();
    }
    cache.entries.push(Entry {
        block,
        data: *buf,
        dirty: true,
    });
    true
}

pub fn flush(disk: usize) -> bool {
    let mut caches = CACHES.lock();
    if caches.len() <= disk {
        return true;
    }
    let cache = &mut caches[disk];
    let mut ok = true;
    for entry in cache.entries.iter_mut() {
        if entry.dirty && !raw_write(disk, entry.block, &entry.data) {
            ok = false;
        }
        entry.dirty = false;
    }
    ok
}
