use core::cell::UnsafeCell;
use core::fmt::Debug;

use alloc::boxed::Box;
use alloc::vec::Vec;
use ext4_view::{Ext4, Ext4Read};
use log::info;
use spin::Mutex;

use crate::arch::pci;
use crate::fs::blockcache;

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
        let mut block = [0u8; 1024];
        let mut position = start_byte;
        let mut offset = 0usize;
        while offset < dst.len() {
            let index = (position / 1024) as u32;
            let within = (position % 1024) as usize;
            let count = (1024 - within).min(dst.len() - offset);
            if !blockcache::read_block(self.disk, index, &mut block) {
                return Err(Box::new(ReadError));
            }
            dst[offset..offset + count].copy_from_slice(&block[within..within + count]);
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
static WRITE_CACHE: Mutex<Vec<(alloc::string::String, Vec<u8>)>> = Mutex::new(Vec::new());

pub fn mount() -> bool {
    for disk in [1usize, 0] {
        if disk >= pci::disk_count() {
            continue;
        }
        let mut sb = [0u8; 512];
        if !pci::read_sector(disk, 2, &mut sb) {
            continue;
        }
        let log_block_size = u32::from_le_bytes([sb[24], sb[25], sb[26], sb[27]]);
        if log_block_size != 0 {
            continue;
        }
        let first_data_block = u32::from_le_bytes([sb[20], sb[21], sb[22], sb[23]]);
        let blocks_per_group = u32::from_le_bytes([sb[32], sb[33], sb[34], sb[35]]);
        let inodes_per_group = u32::from_le_bytes([sb[40], sb[41], sb[42], sb[43]]);
        let inode_size = u16::from_le_bytes([sb[88], sb[89]]) as usize;
        let blocks_count = u32::from_le_bytes([sb[4], sb[5], sb[6], sb[7]]);
        let groups = (blocks_count.saturating_sub(first_data_block) + blocks_per_group - 1)
            / blocks_per_group;
        let mut desc = [0u8; 512];
        if !pci::read_sector(disk, (first_data_block + 1) as u64 * 2, &mut desc) {
            continue;
        }
        let block_bitmap = u32::from_le_bytes([desc[0], desc[1], desc[2], desc[3]]);
        let inode_bitmap = u32::from_le_bytes([desc[4], desc[5], desc[6], desc[7]]);
        let inode_table = u32::from_le_bytes([desc[8], desc[9], desc[10], desc[11]]);
        let reader = DiskReader { disk };
        match Ext4::load(Box::new(reader)) {
            Ok(volume) => {
                unsafe { *FS.0.get() = Some(volume) };
                *GEO.lock() = Some(Geometry {
                    disk,
                    first_data_block,
                    blocks_per_group,
                    inodes_per_group,
                    inode_size,
                    groups,
                    block_bitmap,
                    inode_bitmap,
                    inode_table,
                    desc_block: first_data_block + 1,
                });
                let Some(geo) = GEO.lock().as_ref().cloned() else {
                    continue;
                };
                let mut sb_high = [0u8; 512];
                if pci::read_sector(disk, 3, &mut sb_high) {
                    let orphan_ino = u32::from_le_bytes([
                        sb_high[128],
                        sb_high[129],
                        sb_high[130],
                        sb_high[131],
                    ]);
                    if orphan_ino == 0 {
                        info!("orphan file ok (none)");
                    }
                    if orphan_ino != 0 {
                        let mut inode = [0u8; 256];
                        if inode_read(disk, &geo, orphan_ino, &mut inode) {
                            let blocks = extent_data_blocks(&inode);
                            let mut clean = true;
                            for block in &blocks {
                                let mut data = [0u8; BLOCK];
                                if !read_block(disk, *block, &mut data) {
                                    clean = false;
                                    break;
                                }
                                let tail = u32::from_le_bytes([
                                    data[1016], data[1017], data[1018], data[1019],
                                ]);
                                let body_clean = data[..1016].iter().all(|byte| *byte == 0)
                                    && (tail == 0x0B10_CA04 || tail == 0)
                                    && data[1020..1024].iter().all(|byte| *byte == 0);
                                if !body_clean {
                                    clean = false;
                                    break;
                                }
                            }
                            if clean {
                                info!("orphan file ok ({} blocks)", blocks.len());
                            } else {
                                for block in &blocks {
                                    write_block(disk, *block, &[0u8; BLOCK]);
                                }
                                blockcache::flush(disk);
                                info!("orphan file cleared ({} blocks)", blocks.len());
                            }
                        }
                    }
                }
                info!("ext4 volume mounted from disk {}", disk);
                return true;
            }
            Err(_) => continue,
        }
    }
    false
}

pub fn exists(path: &str) -> bool {
    if GEO.lock().is_some() && exists_disk(path) {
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
    {
        let cache = WRITE_CACHE.lock();
        if let Some(entry) = cache.iter().find(|entry| entry.0.as_str() == path) {
            let start = offset as usize;
            if start >= entry.1.len() {
                return 0;
            }
            let count = buf.len().min(entry.1.len() - start);
            buf[..count].copy_from_slice(&entry.1[start..start + count]);
            return count;
        }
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
        let count = file.read_bytes(buf).unwrap_or(0);
        log::info!(
            "crate read {} off {} -> {} first {:#x}",
            path,
            offset,
            count,
            buf.first().copied().unwrap_or(0)
        );
        count
    }
}

pub fn ensure(path: &str) -> bool {
    if exists_disk(path) {
        return true;
    }
    native_create(path)
}

#[derive(Clone)]
struct Geometry {
    disk: usize,
    first_data_block: u32,
    blocks_per_group: u32,
    inodes_per_group: u32,
    inode_size: usize,
    groups: u32,
    block_bitmap: u32,
    inode_bitmap: u32,
    inode_table: u32,
    desc_block: u32,
}

fn group_first_block(geo: &Geometry, g: u32) -> u32 {
    geo.first_data_block + g * geo.blocks_per_group
}

fn group_of_block(geo: &Geometry, block: u32) -> u32 {
    (block - geo.first_data_block) / geo.blocks_per_group
}

fn group_desc(disk: usize, geo: &Geometry, g: u32) -> Option<(u32, u32, u32)> {
    let byte = (g as usize * 32) as u64;
    let mut desc = [0u8; BLOCK];
    if !read_block(
        disk,
        geo.desc_block + (byte / BLOCK as u64) as u32,
        &mut desc,
    ) {
        return None;
    }
    let within = (byte % BLOCK as u64) as usize;
    let bb = u32::from_le_bytes([
        desc[within],
        desc[within + 1],
        desc[within + 2],
        desc[within + 3],
    ]);
    let ib = u32::from_le_bytes([
        desc[within + 4],
        desc[within + 5],
        desc[within + 6],
        desc[within + 7],
    ]);
    let it = u32::from_le_bytes([
        desc[within + 8],
        desc[within + 9],
        desc[within + 10],
        desc[within + 11],
    ]);
    Some((bb, ib, it))
}

static GEO: Mutex<Option<Geometry>> = Mutex::new(None);

const BLOCK: usize = 1024;
const CRC32C_POLY: u32 = 0x82F6_3B78;

pub fn crc32c_update(mut crc: u32, data: &[u8]) -> u32 {
    crc = !crc;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ CRC32C_POLY
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
const ROOT_INO: u32 = 2;
const JOURNAL_INO: u32 = 8;
const EXTENTS_FL: u32 = 0x0008_0000;

fn read_block(disk: usize, block: u32, out: &mut [u8; BLOCK]) -> bool {
    blockcache::read_block(disk, block, out)
}

fn write_block(disk: usize, block: u32, buf: &[u8; BLOCK]) -> bool {
    blockcache::write_block(disk, block, buf)
}

fn inode_read(disk: usize, geo: &Geometry, ino: u32, out: &mut [u8; 256]) -> bool {
    let group = (ino - 1) / geo.inodes_per_group;
    let index = (ino - 1) % geo.inodes_per_group;
    let offset = index as usize * geo.inode_size;
    let Some((_, _, inode_table)) = group_desc(disk, geo, group) else {
        return false;
    };
    let block = inode_table + (offset / BLOCK) as u32;
    let within = offset % BLOCK;
    let mut data = [0u8; BLOCK];
    if !read_block(disk, block, &mut data) {
        return false;
    }
    if within + 256 <= BLOCK {
        out.copy_from_slice(&data[within..within + 256]);
        return true;
    }
    let mut next = [0u8; BLOCK];
    if !read_block(disk, block + 1, &mut next) {
        return false;
    }
    let head = BLOCK - within;
    out[..head].copy_from_slice(&data[within..]);
    out[head..].copy_from_slice(&next[..256 - head]);
    true
}

fn inode_write(disk: usize, geo: &Geometry, ino: u32, inode: &[u8; 256]) -> bool {
    let group = (ino - 1) / geo.inodes_per_group;
    let index = (ino - 1) % geo.inodes_per_group;
    let offset = index as usize * geo.inode_size;
    let Some((_, _, inode_table)) = group_desc(disk, geo, group) else {
        return false;
    };
    let block = inode_table + (offset / BLOCK) as u32;
    let within = offset % BLOCK;
    let mut data = [0u8; BLOCK];
    if !read_block(disk, block, &mut data) {
        return false;
    }
    if within + 256 <= BLOCK {
        data[within..within + 256].copy_from_slice(inode);
        return write_block(disk, block, &data);
    }
    let mut next = [0u8; BLOCK];
    if !read_block(disk, block + 1, &mut next) {
        return false;
    }
    let head = BLOCK - within;
    data[within..].copy_from_slice(&inode[..head]);
    next[..256 - head].copy_from_slice(&inode[head..]);
    write_block(disk, block, &data) && write_block(disk, block + 1, &next)
}

fn first_extent_block(inode: &[u8; 256]) -> Option<(u32, u32)> {
    let magic = u16::from_le_bytes([inode[40], inode[41]]);
    let entries = u16::from_le_bytes([inode[42], inode[43]]);
    let depth = u16::from_le_bytes([inode[46], inode[47]]);
    log::debug!(
        "extent block: magic {:#x} entries {} depth {}",
        magic,
        entries,
        depth
    );
    if magic != 0xF30A {
        return None;
    }
    if depth != 0 || entries == 0 {
        return None;
    }
    let entry = &inode[52..64];
    let start = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]);
    let len = u16::from_le_bytes([entry[4], entry[5]]) as u32;
    Some((start, len))
}

fn extent_data_blocks(inode: &[u8; 256]) -> Vec<u32> {
    let magic = u16::from_le_bytes([inode[40], inode[41]]);
    let entries = u16::from_le_bytes([inode[42], inode[43]]) as usize;
    let depth = u16::from_le_bytes([inode[46], inode[47]]);
    let mut blocks = Vec::new();
    if magic != 0xF30A || depth != 0 {
        return blocks;
    }
    for slot in 0..entries.min(6) {
        let at = 52 + slot * 12;
        let len = u16::from_le_bytes([inode[at + 4], inode[at + 5]]) as u64;
        let hi = u16::from_le_bytes([inode[at + 6], inode[at + 7]]) as u64;
        let lo = u32::from_le_bytes([inode[at + 8], inode[at + 9], inode[at + 10], inode[at + 11]])
            as u64;
        let start = (hi << 32) | lo;
        for step in 0..len {
            blocks.push((start + step) as u32);
        }
    }
    blocks
}

fn extent_append(inode: &mut [u8; 256], logical: u32, start: u32, len: u32) -> bool {
    let entries = u16::from_le_bytes([inode[42], inode[43]]) as usize;
    let max = u16::from_le_bytes([inode[44], inode[45]]) as usize;
    if entries >= max {
        return false;
    }
    let entry = 52 + entries * 12;
    inode[entry..entry + 4].copy_from_slice(&logical.to_le_bytes());
    inode[entry + 4..entry + 6].copy_from_slice(&(len as u16).to_le_bytes());
    inode[entry + 6..entry + 8].copy_from_slice(&0u16.to_le_bytes());
    inode[entry + 8..entry + 12].copy_from_slice(&start.to_le_bytes());
    inode[42..44].copy_from_slice(&((entries + 1) as u16).to_le_bytes());
    true
}

fn bitmap_alloc_group(disk: usize, geo: &Geometry, g: u32, is_inode: bool) -> Option<u32> {
    let Some((block_bitmap, inode_bitmap, _)) = group_desc(disk, geo, g) else {
        return None;
    };
    let bitmap = if is_inode { inode_bitmap } else { block_bitmap };
    let mut block = [0u8; BLOCK];
    if !read_block(disk, bitmap, &mut block) {
        return None;
    }
    let total = if is_inode {
        geo.inodes_per_group as usize
    } else {
        geo.blocks_per_group as usize
    }
    .min(BLOCK * 8);
    let mut bit = 0usize;
    let mut found = None;
    while bit < total {
        let byte = block[bit / 8];
        if byte & (1 << (bit % 8)) == 0 {
            block[bit / 8] |= 1 << (bit % 8);
            found = Some(bit);
            break;
        }
        bit += 1;
    }
    let bit = found?;
    if !write_block(disk, bitmap, &block) {
        return None;
    }
    let desc_byte = (g as usize * 32) as u64;
    let desc_block = geo.desc_block + (desc_byte / BLOCK as u64) as u32;
    let desc_off = (desc_byte % BLOCK as u64) as usize + if is_inode { 16 } else { 12 };
    let mut desc = [0u8; BLOCK];
    if !read_block(disk, desc_block, &mut desc) {
        return None;
    }
    let count = u16::from_le_bytes([desc[desc_off], desc[desc_off + 1]]);
    let count = count.saturating_sub(1);
    desc[desc_off..desc_off + 2].copy_from_slice(&count.to_le_bytes());
    if !write_block(disk, desc_block, &desc) {
        return None;
    }
    Some(bit as u32)
}

fn bitmap_free_group(disk: usize, geo: &Geometry, g: u32, bit: u32, is_inode: bool) -> bool {
    let Some((block_bitmap, inode_bitmap, _)) = group_desc(disk, geo, g) else {
        return false;
    };
    let bitmap = if is_inode { inode_bitmap } else { block_bitmap };
    let mut block = [0u8; BLOCK];
    if !read_block(disk, bitmap, &mut block) {
        return false;
    }
    block[(bit / 8) as usize] &= !(1 << (bit % 8));
    if !write_block(disk, bitmap, &block) {
        return false;
    }
    let desc_byte = (g as usize * 32) as u64;
    let desc_block = geo.desc_block + (desc_byte / BLOCK as u64) as u32;
    let desc_off = (desc_byte % BLOCK as u64) as usize + if is_inode { 16 } else { 12 };
    let mut desc = [0u8; BLOCK];
    if !read_block(disk, desc_block, &mut desc) {
        return false;
    }
    let count = u16::from_le_bytes([desc[desc_off], desc[desc_off + 1]]);
    let count = count.saturating_add(1);
    desc[desc_off..desc_off + 2].copy_from_slice(&count.to_le_bytes());
    write_block(disk, desc_block, &desc)
}

fn inode_alloc(disk: usize, geo: &Geometry) -> Option<(u32, u32)> {
    for g in 0..geo.groups {
        if let Some(bit) = bitmap_alloc_group(disk, geo, g, true) {
            let ino = g * geo.inodes_per_group + bit + 1;
            return Some((ino, g));
        }
    }
    None
}

fn block_alloc(disk: usize, geo: &Geometry) -> Option<(u32, u32)> {
    for g in 0..geo.groups {
        if let Some(bit) = bitmap_alloc_group(disk, geo, g, false) {
            let block = group_first_block(geo, g) + bit;
            return Some((block, g));
        }
    }
    None
}

fn block_free(disk: usize, geo: &Geometry, block: u32) -> bool {
    let g = group_of_block(geo, block);
    let bit = block - group_first_block(geo, g);
    bitmap_free_group(disk, geo, g, bit, false)
}

fn inode_free(disk: usize, geo: &Geometry, ino: u32) -> bool {
    let g = (ino - 1) / geo.inodes_per_group;
    let bit = (ino - 1) % geo.inodes_per_group;
    bitmap_free_group(disk, geo, g, bit, true)
}

fn dir_lookup(disk: usize, geo: &Geometry, name: &str) -> Option<u32> {
    let mut current = ROOT_INO;
    for component in name.split('/').filter(|component| !component.is_empty()) {
        current = lookup_in(disk, geo, current, component)?;
    }
    Some(current)
}

fn parent_leaf(path: &str) -> Option<(&str, &str)> {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.rfind('/') {
        Some(index) => Some((&trimmed[..index], &trimmed[index + 1..])),
        None => Some(("", trimmed)),
    }
}

fn dir_ino_of(disk: usize, geo: &Geometry, dir_path: &str) -> Option<u32> {
    if dir_path.is_empty() {
        Some(ROOT_INO)
    } else {
        dir_lookup(disk, geo, dir_path)
    }
}

fn remove_in(disk: usize, geo: &Geometry, dir_ino: u32, name: &str) -> bool {
    let mut inode = [0u8; 256];
    if !inode_read(disk, geo, dir_ino, &mut inode) {
        return false;
    }
    let Some((start, len)) = first_extent_block(&inode) else {
        return false;
    };
    let mut block = [0u8; BLOCK];
    for index in 0..len {
        if !read_block(disk, start + index, &mut block) {
            return false;
        }
        let mut offset = 0usize;
        let mut previous = None;
        while offset + 8 <= BLOCK {
            let rec_len = u16::from_le_bytes([block[offset + 4], block[offset + 5]]) as usize;
            if rec_len < 8 || offset + rec_len > BLOCK {
                break;
            }
            let name_len = block[offset + 6] as usize;
            if name_len == name.len()
                && &block[offset + 8..offset + 8 + name_len] == name.as_bytes()
            {
                match previous {
                    Some(prev) => {
                        let prev_len =
                            u16::from_le_bytes([block[prev + 4], block[prev + 5]]) as usize;
                        let merged = prev_len + rec_len;
                        block[prev + 4..prev + 6].copy_from_slice(&(merged as u16).to_le_bytes());
                    }
                    None => {
                        block[offset..offset + 4].copy_from_slice(&0u32.to_le_bytes());
                        block[offset + 6] = 0;
                    }
                }
                return write_block(disk, start + index, &block);
            }
            previous = Some(offset);
            offset += rec_len;
        }
    }
    false
}

fn bump_desc(disk: usize, geo: &Geometry, offset: usize, delta: i32) {
    let mut desc = [0u8; BLOCK];
    if !read_block(disk, geo.desc_block, &mut desc) {
        return;
    }
    let count = u16::from_le_bytes([desc[offset], desc[offset + 1]]) as i32;
    let updated = (count + delta).max(0) as u16;
    desc[offset..offset + 2].copy_from_slice(&updated.to_le_bytes());
    write_block(disk, geo.desc_block, &desc);
}

fn free_extent_blocks(disk: usize, geo: &Geometry, inode: &[u8; 256]) -> u32 {
    let entries = u16::from_le_bytes([inode[42], inode[43]]) as usize;
    let mut freed = 0u32;
    for index in 0..entries {
        let entry = 52 + index * 12;
        let len = u16::from_le_bytes([inode[entry + 4], inode[entry + 5]]) as u32;
        let start = u32::from_le_bytes([
            inode[entry + 8],
            inode[entry + 9],
            inode[entry + 10],
            inode[entry + 11],
        ]);
        for step in 0..len {
            if block_free(disk, geo, start + step) {
                freed += 1;
            }
        }
    }
    freed
}

pub fn native_mkdir(path: &str) -> bool {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let Some(geo) = GEO.lock().as_ref().cloned() else {
            return false;
        };
        let disk = geo.disk;
        if dir_lookup(disk, &geo, path).is_some() {
            return true;
        }
        let Some((parent, leaf)) = parent_leaf(path) else {
            return false;
        };
        let Some(parent_ino) = dir_ino_of(disk, &geo, parent) else {
            return false;
        };
        let Some((dir_ino, _)) = inode_alloc(disk, &geo) else {
            return false;
        };
        let Some((block_no, _)) = block_alloc(disk, &geo) else {
            return false;
        };
        sb_free_blocks(disk, 1);
        let mut data = [0u8; BLOCK];
        data[0..4].copy_from_slice(&dir_ino.to_le_bytes());
        data[4..6].copy_from_slice(&12u16.to_le_bytes());
        data[6] = 1;
        data[7] = 2;
        data[8] = b'.';
        data[12..16].copy_from_slice(&ROOT_INO.to_le_bytes());
        data[16..18].copy_from_slice(&(BLOCK as u16 - 12).to_le_bytes());
        data[18] = 2;
        data[19] = 2;
        data[20] = b'.';
        data[21] = b'.';
        write_block(disk, block_no, &data);
        let mut inode = [0u8; 256];
        inode[0..2].copy_from_slice(&0x41EDu16.to_le_bytes());
        inode[4..8].copy_from_slice(&(BLOCK as u32).to_le_bytes());
        inode[26..28].copy_from_slice(&2u16.to_le_bytes());
        inode[28..32].copy_from_slice(&2u32.to_le_bytes());
        inode[32..36].copy_from_slice(&EXTENTS_FL.to_le_bytes());
        inode[40] = 0x0A;
        inode[41] = 0xF3;
        inode[42..44].copy_from_slice(&1u16.to_le_bytes());
        inode[44] = 4;
        inode[56..58].copy_from_slice(&1u16.to_le_bytes());
        inode[60..64].copy_from_slice(&block_no.to_le_bytes());
        if !inode_write(disk, &geo, dir_ino, &inode) {
            return false;
        }
        if !insert_in(disk, &geo, parent_ino, leaf, dir_ino) {
            return false;
        }
        sb_free_inodes(disk, 1);
        blockcache::flush(disk);
        remount();
        true
    })
}

pub fn native_unlink(path: &str, remove_dir: bool) -> bool {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let Some(geo) = GEO.lock().as_ref().cloned() else {
            return false;
        };
        let disk = geo.disk;
        let Some(ino) = dir_lookup(disk, &geo, path) else {
            return false;
        };
        if ino <= 11 {
            return false;
        }
        let Some((parent, leaf)) = parent_leaf(path) else {
            return false;
        };
        let Some(parent_ino) = dir_ino_of(disk, &geo, parent) else {
            return false;
        };
        let mut inode = [0u8; 256];
        if !inode_read(disk, &geo, ino, &mut inode) {
            return false;
        }
        let is_dir = u16::from_le_bytes([inode[0], inode[1]]) & 0xF000 == 0x4000;
        if is_dir != remove_dir {
            return false;
        }
        if is_dir {
            let entries = list_dir_ino(disk, &geo, ino).unwrap_or_default();
            if entries
                .iter()
                .any(|(name, entry_ino, _)| *entry_ino != 0 && name != "." && name != "..")
            {
                return false;
            }
            if free_extent_blocks(disk, &geo, &inode) > 0 {
                sb_free_blocks(disk, 1);
            }
        } else {
            let freed = free_extent_blocks(disk, &geo, &inode);
            if freed > 0 {
                sb_free_blocks(disk, freed);
            }
        }
        let _ = inode_free(disk, &geo, ino);
        sb_free_inodes(disk, 1);
        inode[26..28].copy_from_slice(&0u16.to_le_bytes());
        inode[44..48].copy_from_slice(&1u32.to_le_bytes());
        inode[42..44].copy_from_slice(&0u16.to_le_bytes());
        let _ = inode_write(disk, &geo, ino, &inode);
        if !remove_in(disk, &geo, parent_ino, leaf) {
            return false;
        }
        blockcache::flush(disk);
        remount();
        true
    })
}

fn list_dir_ino(
    disk: usize,
    geo: &Geometry,
    ino: u32,
) -> Option<alloc::vec::Vec<(alloc::string::String, u32, bool)>> {
    let mut inode = [0u8; 256];
    if !inode_read(disk, geo, ino, &mut inode) {
        return None;
    }
    let (start, len) = first_extent_block(&inode)?;
    let mut entries = alloc::vec::Vec::new();
    let mut block = [0u8; BLOCK];
    for index in 0..len {
        if !read_block(disk, start + index, &mut block) {
            return None;
        }
        let mut offset = 0usize;
        while offset + 8 <= BLOCK {
            let entry_ino = u32::from_le_bytes([
                block[offset],
                block[offset + 1],
                block[offset + 2],
                block[offset + 3],
            ]);
            let rec_len = u16::from_le_bytes([block[offset + 4], block[offset + 5]]) as usize;
            if rec_len < 8 || offset + rec_len > BLOCK {
                break;
            }
            let name_len = block[offset + 6] as usize;
            let ftype = block[offset + 7];
            if name_len > 0 {
                let name = alloc::string::String::from_utf8_lossy(
                    &block[offset + 8..offset + 8 + name_len],
                )
                .into_owned();
                entries.push((name, entry_ino, ftype == 2));
            }
            offset += rec_len;
        }
    }
    Some(entries)
}

pub fn native_rename(old_path: &str, new_path: &str) -> bool {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let Some(geo) = GEO.lock().as_ref().cloned() else {
            return false;
        };
        let disk = geo.disk;
        let Some(ino) = dir_lookup(disk, &geo, old_path) else {
            return false;
        };
        let Some((old_parent, old_leaf)) = parent_leaf(old_path) else {
            return false;
        };
        let Some((new_parent, new_leaf)) = parent_leaf(new_path) else {
            return false;
        };
        let Some(old_pino) = dir_ino_of(disk, &geo, old_parent) else {
            return false;
        };
        let Some(new_pino) = dir_ino_of(disk, &geo, new_parent) else {
            return false;
        };
        if let Some(existing) = lookup_in(disk, &geo, new_pino, new_leaf)
            && existing != ino
        {
            let mut inode = [0u8; 256];
            if !inode_read(disk, &geo, existing, &mut inode) {
                return false;
            }
            if u16::from_le_bytes([inode[0], inode[1]]) & 0xF000 == 0x4000 {
                return false;
            }
            let freed = free_extent_blocks(disk, &geo, &inode);
            if freed > 0 {
                sb_free_blocks(disk, freed);
            }
            let _ = inode_free(disk, &geo, existing);
            if !remove_in(disk, &geo, new_pino, new_leaf) {
                return false;
            }
        }
        if !insert_in(disk, &geo, new_pino, new_leaf, ino) {
            return false;
        }
        if !remove_in(disk, &geo, old_pino, old_leaf) {
            return false;
        }
        blockcache::flush(disk);
        remount();
        true
    })
}

fn lookup_in(disk: usize, geo: &Geometry, dir_ino: u32, name: &str) -> Option<u32> {
    let mut inode = [0u8; 256];
    if !inode_read(disk, geo, dir_ino, &mut inode) {
        return None;
    }
    let (start, len) = first_extent_block(&inode)?;
    let mut block = [0u8; BLOCK];
    for index in 0..len {
        if !read_block(disk, start + index, &mut block) {
            return None;
        }
        let mut offset = 0usize;
        while offset + 8 <= BLOCK {
            let entry_ino = u32::from_le_bytes([
                block[offset],
                block[offset + 1],
                block[offset + 2],
                block[offset + 3],
            ]);
            let rec_len = u16::from_le_bytes([block[offset + 4], block[offset + 5]]) as usize;
            if rec_len < 8 || offset + rec_len > BLOCK {
                break;
            }
            let name_len = block[offset + 6] as usize;
            if entry_ino != 0 && name_len == name.len() {
                let candidate = &block[offset + 8..offset + 8 + name_len];
                if candidate == name.as_bytes() {
                    return Some(entry_ino);
                }
            }
            offset += rec_len;
        }
    }
    None
}

pub fn list(path: &str) -> Option<alloc::vec::Vec<(alloc::string::String, u64, bool)>> {
    let guard = GEO.lock();
    let geo = guard.as_ref()?;
    let ino = if path.is_empty() {
        ROOT_INO
    } else {
        dir_lookup(geo.disk, geo, path)?
    };
    let mut inode = [0u8; 256];
    if !inode_read(geo.disk, geo, ino, &mut inode) {
        return None;
    }
    let (start, len) = first_extent_block(&inode)?;
    let mut entries = alloc::vec::Vec::new();
    let mut block = [0u8; BLOCK];
    for index in 0..len {
        if !read_block(geo.disk, start + index, &mut block) {
            return None;
        }
        let mut offset = 0usize;
        while offset + 8 <= BLOCK {
            let entry_ino = u32::from_le_bytes([
                block[offset],
                block[offset + 1],
                block[offset + 2],
                block[offset + 3],
            ]);
            let rec_len = u16::from_le_bytes([block[offset + 4], block[offset + 5]]) as usize;
            if rec_len < 8 || offset + rec_len > BLOCK {
                break;
            }
            let name_len = block[offset + 6] as usize;
            let ftype = block[offset + 7];
            if entry_ino != 0 && name_len > 0 {
                let name = alloc::string::String::from_utf8_lossy(
                    &block[offset + 8..offset + 8 + name_len],
                )
                .into_owned();
                entries.push((name, entry_ino as u64, ftype == 2));
            }
            offset += rec_len;
        }
    }
    Some(entries)
}

fn insert_in(disk: usize, geo: &Geometry, dir_ino: u32, name: &str, ino: u32) -> bool {
    let mut inode = [0u8; 256];
    if !inode_read(disk, geo, dir_ino, &mut inode) {
        return false;
    }
    let Some((start, _len)) = first_extent_block(&inode) else {
        return false;
    };
    let mut block = [0u8; BLOCK];
    if !read_block(disk, start, &mut block) {
        return false;
    }
    let need = (8 + name.len()).div_ceil(4) * 4;
    let mut offset = 0usize;
    while offset + 8 <= BLOCK {
        let rec_len = u16::from_le_bytes([block[offset + 4], block[offset + 5]]) as usize;
        if rec_len == 0 || offset + rec_len > BLOCK {
            return false;
        }
        let name_len = block[offset + 6] as usize;
        let minimal = (8 + name_len).div_ceil(4) * 4;
        if rec_len - minimal >= need {
            block[offset + 4..offset + 6].copy_from_slice(&(minimal as u16).to_le_bytes());
            let tail = offset + minimal;
            block[tail..tail + 4].copy_from_slice(&ino.to_le_bytes());
            let tail_rec = (rec_len - minimal) as u16;
            block[tail + 4..tail + 6].copy_from_slice(&tail_rec.to_le_bytes());
            block[tail + 6] = name.len() as u8;
            block[tail + 7] = 1;
            block[tail + 8..tail + 8 + name.len()].copy_from_slice(name.as_bytes());
            return write_block(disk, start, &block);
        }
        offset += rec_len;
    }
    false
}

pub fn is_dir(path: &str) -> bool {
    stat(path).is_some_and(|info| info.mode & 0xF000 == 0x4000)
}

pub fn stat(path: &str) -> Option<crate::fs::vfs::StatInfo> {
    let guard = GEO.lock();
    let geo = guard.as_ref()?;
    let ino = dir_lookup(geo.disk, geo, path)?;
    let mut inode = [0u8; 256];
    if !inode_read(geo.disk, geo, ino, &mut inode) {
        return None;
    }
    let mode = u16::from_le_bytes([inode[0], inode[1]]);
    let nlink = u16::from_le_bytes([inode[26], inode[27]]) as u32;
    let size = u32::from_le_bytes([inode[4], inode[5], inode[6], inode[7]]) as u64;
    Some(crate::fs::vfs::StatInfo {
        ino: ino as u64,
        mode,
        nlink,
        size,
    })
}

pub fn size(path: &str) -> Option<u64> {
    let guard = GEO.lock();
    let geo = guard.as_ref()?;
    let ino = dir_lookup(geo.disk, geo, path)?;
    let mut inode = [0u8; 256];
    if !inode_read(geo.disk, geo, ino, &mut inode) {
        return None;
    }
    let size = u32::from_le_bytes([inode[4], inode[5], inode[6], inode[7]]) as u64;
    Some(size)
}

fn bitmap_free(
    disk: usize,
    geo: &Geometry,
    bitmap: u32,
    bit: u32,
    desc_offset_free: usize,
) -> bool {
    let mut block = [0u8; BLOCK];
    if !read_block(disk, bitmap, &mut block) {
        return false;
    }
    block[(bit / 8) as usize] &= !(1 << (bit % 8));
    if !write_block(disk, bitmap, &block) {
        return false;
    }
    let mut desc = [0u8; BLOCK];
    if !read_block(disk, geo.desc_block, &mut desc) {
        return false;
    }
    let count = u16::from_le_bytes([desc[desc_offset_free], desc[desc_offset_free + 1]]);
    let count = count.saturating_add(1);
    desc[desc_offset_free..desc_offset_free + 2].copy_from_slice(&count.to_le_bytes());
    write_block(disk, geo.desc_block, &desc)
}

pub fn truncate(path: &str) {
    let Some(geo) = GEO.lock().as_ref().cloned() else {
        return;
    };
    let disk = geo.disk;
    let Some(ino) = dir_lookup(disk, &geo, path) else {
        return;
    };
    let mut inode = [0u8; 256];
    if !inode_read(disk, &geo, ino, &mut inode) {
        return;
    }
    let entries = u16::from_le_bytes([inode[42], inode[43]]) as usize;
    let mut freed = 0u32;
    for index in 0..entries {
        let entry = 52 + index * 12;
        let len = u16::from_le_bytes([inode[entry + 4], inode[entry + 5]]) as u32;
        let start = u32::from_le_bytes([
            inode[entry + 8],
            inode[entry + 9],
            inode[entry + 10],
            inode[entry + 11],
        ]);
        for step in 0..len {
            if block_free(disk, &geo, start + step) {
                freed += 1;
            }
        }
        inode[entry + 4] = 0;
        inode[entry + 5] = 0;
    }
    if freed > 0 {
        sb_free_blocks(disk, freed);
    }
    inode[4..8].copy_from_slice(&0u32.to_le_bytes());
    inode[42..44].copy_from_slice(&0u16.to_le_bytes());
    if inode_write(disk, &geo, ino, &inode) {
        blockcache::flush(disk);
        remount();
    }
}

pub fn exists_disk(path: &str) -> bool {
    let guard = GEO.lock();
    let Some(geo) = guard.as_ref() else {
        return false;
    };
    dir_lookup(geo.disk, geo, path).is_some()
}

pub fn native_create(path: &str) -> bool {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let Some(geo) = GEO.lock().as_ref().cloned() else {
            return false;
        };
        if dir_lookup(geo.disk, &geo, path).is_some() {
            return true;
        }
        let Some((parent, leaf)) = parent_leaf(path) else {
            return false;
        };
        let Some(parent_ino) = dir_ino_of(geo.disk, &geo, parent) else {
            return false;
        };
        let _ = parent_ino;
        let Some((ino, _)) = inode_alloc(geo.disk, &geo) else {
            return false;
        };
        let mut inode = [0u8; 256];
        inode[0..2].copy_from_slice(&0x81A4u16.to_le_bytes());
        inode[26..28].copy_from_slice(&1u16.to_le_bytes());
        inode[32..36].copy_from_slice(&EXTENTS_FL.to_le_bytes());
        inode[40] = 0x0A;
        inode[41] = 0xF3;
        inode[44] = 4;
        inode[56..58].copy_from_slice(&1u16.to_le_bytes());
        inode[60..64].copy_from_slice(&0u32.to_le_bytes());
        let real_ino = ino;
        let parent_final = if parent.is_empty() {
            ROOT_INO
        } else {
            dir_ino_of(geo.disk, &geo, parent).unwrap_or(ROOT_INO)
        };
        let ok = inode_write(geo.disk, &geo, real_ino, &inode)
            && insert_in(geo.disk, &geo, parent_final, leaf, real_ino);
        if !ok {
            log::debug!("native create failed");
            return false;
        }
        sb_free_inodes(geo.disk, 1);
        blockcache::flush(geo.disk);
        remount();
        true
    })
}

pub fn remount() {
    let disk = GEO.lock().as_ref().map(|geo| geo.disk);
    let Some(disk) = disk else {
        return;
    };
    let reader = DiskReader { disk };
    if let Ok(volume) = Ext4::load(Box::new(reader)) {
        unsafe { *FS.0.get() = Some(volume) };
    }
}

fn sb_counter(disk: usize, offset: usize, delta: u32) -> bool {
    let mut block = [0u8; BLOCK];
    if !blockcache::read_block(disk, 1, &mut block) {
        return false;
    }
    let count = u32::from_le_bytes([
        block[offset],
        block[offset + 1],
        block[offset + 2],
        block[offset + 3],
    ]);
    let count = count.saturating_sub(delta);
    block[offset..offset + 4].copy_from_slice(&count.to_le_bytes());
    blockcache::write_block(disk, 1, &block)
}

fn sb_free_blocks(disk: usize, delta: u32) -> bool {
    sb_counter(disk, 12, delta)
}

fn sb_free_inodes(disk: usize, delta: u32) -> bool {
    sb_counter(disk, 16, delta)
}

fn journal_sb_block(disk: usize, geo: &Geometry) -> Option<u32> {
    let mut inode = [0u8; 256];
    if !inode_read(disk, geo, JOURNAL_INO, &mut inode) {
        return None;
    }
    first_extent_block(&inode).map(|(start, _len)| start)
}

fn be32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn set_be32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}

fn journal_internal_phys(disk: usize, geo: &Geometry, internal: u32) -> Option<u32> {
    let mut inode = [0u8; 256];
    if !inode_read(disk, geo, JOURNAL_INO, &mut inode) {
        return None;
    }
    let entries = u16::from_le_bytes([inode[42], inode[43]]) as usize;
    for index in 0..entries {
        let entry = 52 + index * 12;
        let ee_block = u32::from_le_bytes([
            inode[entry],
            inode[entry + 1],
            inode[entry + 2],
            inode[entry + 3],
        ]);
        let ee_len = u16::from_le_bytes([inode[entry + 4], inode[entry + 5]]) as u32;
        let start = u32::from_le_bytes([
            inode[entry + 8],
            inode[entry + 9],
            inode[entry + 10],
            inode[entry + 11],
        ]);
        if internal >= ee_block && internal < ee_block + ee_len {
            return Some(start + (internal - ee_block));
        }
    }
    None
}

fn journal_commit(disk: usize, geo: &Geometry, blocks: &[(u32, [u8; BLOCK])]) -> bool {
    let Some(jsb_block) = journal_sb_block(disk, geo) else {
        for (block, data) in blocks {
            if !blockcache::write_block(disk, *block, data) {
                return false;
            }
        }
        blockcache::flush(disk);
        return true;
    };
    let mut jsb = [0u8; BLOCK];
    if !read_block(disk, jsb_block, &mut jsb) {
        return false;
    }
    if be32(&jsb, 0) != 0xC03B_3998 {
        return false;
    }
    let maxlen = be32(&jsb, 16);
    let first = be32(&jsb, 24);
    let sequence = be32(&jsb, 88);
    let mut begin = be32(&jsb, 92);
    if begin == 0 {
        begin = first;
    }
    let needed = blocks.len() as u32 + 2;
    if begin + needed > maxlen {
        return false;
    }
    let mut descriptor = [0u8; BLOCK];
    descriptor[0..4].copy_from_slice(&0xC03B_3998u32.to_be_bytes());
    set_be32(&mut descriptor, 4, 1);
    set_be32(&mut descriptor, 8, sequence);
    for (index, (target, _data)) in blocks.iter().enumerate() {
        let tag = 16 + index * 8;
        set_be32(&mut descriptor, tag, *target);
        let flags = if index + 1 == blocks.len() { 0xA } else { 0x2 };
        set_be32(&mut descriptor, tag + 4, flags);
    }
    let Some(descriptor_block) = journal_internal_phys(disk, geo, begin) else {
        return false;
    };
    if !write_block(disk, descriptor_block, &descriptor) {
        return false;
    }
    for (index, (_target, data)) in blocks.iter().enumerate() {
        let Some(data_block) = journal_internal_phys(disk, geo, begin + 1 + index as u32) else {
            return false;
        };
        if !write_block(disk, data_block, data) {
            return false;
        }
    }
    let Some(commit_block) = journal_internal_phys(disk, geo, begin + 1 + blocks.len() as u32)
    else {
        return false;
    };
    let mut commit = [0u8; BLOCK];
    commit[0..4].copy_from_slice(&0xC03B_3998u32.to_be_bytes());
    set_be32(&mut commit, 4, 2);
    set_be32(&mut commit, 8, sequence);
    let mut crc = crc32c_update(0, &descriptor);
    for (_target, data) in blocks {
        crc = crc32c_update(crc, data);
    }
    set_be32(&mut commit, 12, crc);
    if !write_block(disk, commit_block, &commit) {
        return false;
    }
    for (target, data) in blocks {
        if !write_block(disk, *target, data) {
            return false;
        }
    }
    set_be32(&mut jsb, 88, sequence);
    set_be32(&mut jsb, 92, begin + needed);
    write_block(disk, jsb_block, &jsb)
}

pub fn write(path: &str, offset: u64, buf: &[u8]) -> usize {
    let Some(geo) = GEO.lock().as_ref().cloned() else {
        log::info!("native write geo missing {}", path);
        return 0;
    };
    let disk = geo.disk;
    let Some(ino) = dir_lookup(disk, &geo, path) else {
        log::info!("native write lookup miss {}", path);
        return 0;
    };
    let mut inode = [0u8; 256];
    if !inode_read(disk, &geo, ino, &mut inode) {
        log::info!("native write inode miss {}", ino);
        return 0;
    }
    let end = offset as u32 + buf.len() as u32;
    let old_size = u32::from_le_bytes([inode[4], inode[5], inode[6], inode[7]]);
    let mut modified: alloc::vec::Vec<(u32, [u8; BLOCK])> = alloc::vec::Vec::new();
    let mut logical = (offset / BLOCK as u64) as u32;
    let mut written = 0usize;
    let mut extent_end = 0u32;
    while written < buf.len() {
        let within = (offset + written as u64) % BLOCK as u64;
        let count = (buf.len() - written).min(BLOCK - within as usize);
        let mut target = None;
        let entries = u16::from_le_bytes([inode[42], inode[43]]) as usize;
        for index in 0..entries {
            let entry = 52 + index * 12;
            let ee_block = u32::from_le_bytes([
                inode[entry],
                inode[entry + 1],
                inode[entry + 2],
                inode[entry + 3],
            ]);
            let ee_len = u16::from_le_bytes([inode[entry + 4], inode[entry + 5]]) as u32;
            let start = u32::from_le_bytes([
                inode[entry + 8],
                inode[entry + 9],
                inode[entry + 10],
                inode[entry + 11],
            ]);
            if logical >= ee_block && logical < ee_block + ee_len {
                target = Some(start + (logical - ee_block));
                extent_end = ee_block + ee_len;
                break;
            }
        }
        let phys = match target {
            Some(phys) => phys,
            None => {
                let Some((fresh, _)) = block_alloc(disk, &geo) else {
                    log::info!("native write block exhaust {}", path);
                    break;
                };
                sb_free_blocks(disk, 1);
                let blocks_count = u32::from_le_bytes([inode[28], inode[29], inode[30], inode[31]]);
                inode[28..32].copy_from_slice(&(blocks_count + 2).to_le_bytes());
                if !extent_append(&mut inode, logical, fresh, 1) {
                    log::info!("native write extent append fail {}", path);
                    break;
                }
                extent_end = logical + 1;
                fresh
            }
        };
        let mut block = [0u8; BLOCK];
        if !read_block(disk, phys, &mut block) {
            break;
        }
        let slice_start = written;
        let slice_end = written + count;
        block[within as usize..within as usize + count]
            .copy_from_slice(&buf[slice_start..slice_end]);
        modified.push((phys, block));
        written += count;
        logical += 1;
        let _ = extent_end;
    }
    if written == 0 {
        return 0;
    }
    if end > old_size {
        inode[4..8].copy_from_slice(&end.to_le_bytes());
    }
    if !inode_write(disk, &geo, ino, &inode) {
        log::info!("native write inode save fail {}", path);
        return 0;
    }
    if !journal_commit(disk, &geo, &modified) {
        log::info!("native write journal fail {}", path);
        return 0;
    }
    blockcache::flush(geo.disk);
    remount();
    log::info!("native write done {} written {}", path, written);
    written
}
