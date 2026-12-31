use core::cell::UnsafeCell;
use core::fmt::Debug;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use ext4_view::{Ext4, Ext4Read};
use log::info;
use spin::Mutex;

use crate::arch::pci;

const SECTOR: usize = 512;

#[derive(Debug)]
struct ReadError;

impl core::fmt::Display for ReadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "disk read failed")
    }
}

impl core::error::Error for ReadError {}

struct DiskReader {
    disk: usize,
}

impl Ext4Read for DiskReader {
    fn read(
        &mut self,
        start_byte: u64,
        dst: &mut [u8],
    ) -> Result<(), Box<dyn core::error::Error + Send + Sync>> {
        let mut position = start_byte;
        let mut offset = 0usize;
        while offset < dst.len() {
            let mut sector = [0u8; SECTOR];
            let lba = position / SECTOR as u64;
            let within = (position % SECTOR as u64) as usize;
            let count = (SECTOR - within).min(dst.len() - offset);
            if !pci::read_sector(self.disk, lba, &mut sector) {
                return Err(Box::new(ReadError));
            }
            dst[offset..offset + count].copy_from_slice(&sector[within..within + count]);
            offset += count;
            position += count as u64;
        }
        Ok(())
    }
}

struct FsCell(UnsafeCell<Option<Ext4>>);

unsafe impl Sync for FsCell {}

static FS: FsCell = FsCell(UnsafeCell::new(None));
static FS_LOCK: Mutex<()> = Mutex::new(());

struct OverlayEntry {
    path: String,
    data: Vec<u8>,
}

static OVERLAY: Mutex<Vec<OverlayEntry>> = Mutex::new(Vec::new());

pub fn write(path: &str, offset: u64, buf: &[u8]) -> usize {
    let mut overlay = OVERLAY.lock();
    let length = offset as usize + buf.len();
    let entry = overlay.iter_mut().find(|entry| entry.path.as_str() == path);
    match entry {
        Some(entry) => {
            if entry.data.len() < length {
                entry.data.resize(length, 0);
            }
            entry.data[offset as usize..length].copy_from_slice(buf);
        }
        None => {
            let mut data = Vec::new();
            data.resize(length, 0);
            data[offset as usize..length].copy_from_slice(buf);
            overlay.push(OverlayEntry {
                path: String::from(path),
                data,
            });
        }
    }
    buf.len()
}

fn overlay_read(path: &str, offset: u64, buf: &mut [u8]) -> Option<usize> {
    let overlay = OVERLAY.lock();
    let entry = overlay.iter().find(|entry| entry.path.as_str() == path)?;
    let offset = offset as usize;
    if offset >= entry.data.len() {
        return Some(0);
    }
    let count = buf.len().min(entry.data.len() - offset);
    buf[..count].copy_from_slice(&entry.data[offset..offset + count]);
    Some(count)
}

pub fn mount() -> bool {
    for disk in [1usize, 0] {
        if disk >= pci::disk_count() {
            continue;
        }
        let reader = DiskReader { disk };
        match Ext4::load(Box::new(reader)) {
            Ok(volume) => {
                unsafe { *FS.0.get() = Some(volume) };
                info!("ext4 volume mounted from disk {}", disk);
                return true;
            }
            Err(_) => continue,
        }
    }
    false
}

pub fn exists(path: &str) -> bool {
    if OVERLAY
        .lock()
        .iter()
        .any(|entry| entry.path.as_str() == path)
    {
        return true;
    }
    let _guard = FS_LOCK.lock();
    unsafe {
        let Some(volume) = (*FS.0.get()).as_ref() else {
            return false;
        };
        let absolute = alloc::format!("/{}", path);
        volume.exists(&absolute).unwrap_or(false)
    }
}

pub fn read(path: &str, offset: u64, buf: &mut [u8]) -> usize {
    if let Some(count) = overlay_read(path, offset, buf) {
        return count;
    }
    let _guard = FS_LOCK.lock();
    unsafe {
        let Some(volume) = (*FS.0.get()).as_ref() else {
            return 0;
        };
        let absolute = alloc::format!("/{}", path);
        let mut file = match volume.open(&absolute) {
            Ok(file) => file,
            Err(_) => return 0,
        };
        if file.seek_to(offset).is_err() {
            return 0;
        }
        file.read_bytes(buf).unwrap_or(0)
    }
}

pub fn store_path(path: &str) -> String {
    String::from(path)
}
