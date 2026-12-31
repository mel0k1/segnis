use core::cell::UnsafeCell;
use core::fmt::Debug;

use alloc::boxed::Box;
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
                    block_bitmap,
                    inode_bitmap,
                    inode_table,
                    desc_block: first_data_block + 1,
                    journal_block: 0,
                });
                let geo_probe = Geometry {
                    disk,
                    first_data_block: first_data_block,
                    blocks_per_group,
                    inodes_per_group,
                    inode_size,
                    block_bitmap,
                    inode_bitmap,
                    inode_table,
                    desc_block: first_data_block + 1,
                    journal_block: 0,
                };
                for probe in 0..10 {
                    let mut inode = [0u8; 256];
                    inode_read(disk, &geo_probe, 2, &mut inode);
                    log::debug!(
                        "probe {} mode {} magic {:02x}{:02x}",
                        probe,
                        u16::from_le_bytes([inode[0], inode[1]]),
                        inode[40],
                        inode[41]
                    );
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
        log::debug!(
            "ext4 read {} off {} -> {} first {:?}",
            path,
            offset,
            count,
            buf.first()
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
    block_bitmap: u32,
    inode_bitmap: u32,
    inode_table: u32,
    desc_block: u32,
    journal_block: u32,
}

static GEO: Mutex<Option<Geometry>> = Mutex::new(None);

const BLOCK: usize = 1024;
const ROOT_INO: u32 = 2;
const JOURNAL_INO: u32 = 8;
const EXTENTS_FL: u32 = 0x0008_0000;

fn read_block(disk: usize, block: u32, out: &mut [u8; BLOCK]) -> bool {
    let base = block as u64 * 2;
    let mut first = [0u8; 512];
    let mut second = [0u8; 512];
    if !pci::read_sector(disk, base, &mut first) || !pci::read_sector(disk, base + 1, &mut second) {
        return false;
    }
    out[..512].copy_from_slice(&first);
    out[512..].copy_from_slice(&second);
    true
}

fn write_block(disk: usize, block: u32, buf: &[u8; BLOCK]) -> bool {
    let base = block as u64 * 2;
    let mut first = [0u8; 512];
    let mut second = [0u8; 512];
    first.copy_from_slice(&buf[..512]);
    second.copy_from_slice(&buf[512..]);
    pci::write_sector(disk, base, &first) && pci::write_sector(disk, base + 1, &second)
}

fn inode_read(disk: usize, geo: &Geometry, ino: u32, out: &mut [u8; 256]) -> bool {
    let index = (ino - 1) % geo.inodes_per_group;
    let offset = index as usize * geo.inode_size;
    let block = geo.inode_table + (offset / BLOCK) as u32;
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
    let index = (ino - 1) % geo.inodes_per_group;
    let offset = index as usize * geo.inode_size;
    let block = geo.inode_table + (offset / BLOCK) as u32;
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

fn bitmap_alloc(disk: usize, geo: &Geometry, bitmap: u32, desc_offset_free: usize) -> Option<u32> {
    let mut block = [0u8; BLOCK];
    if !read_block(disk, bitmap, &mut block) {
        return None;
    }
    let total = geo.blocks_per_group.max(geo.inodes_per_group) as usize * 8;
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
    let Some(bit) = found else {
        return None;
    };
    if !write_block(disk, bitmap, &block) {
        return None;
    }
    let mut desc = [0u8; BLOCK];
    if !read_block(disk, geo.desc_block, &mut desc) {
        return None;
    }
    let count = u16::from_le_bytes([desc[desc_offset_free], desc[desc_offset_free + 1]]);
    let count = count.saturating_sub(1);
    desc[desc_offset_free..desc_offset_free + 2].copy_from_slice(&count.to_le_bytes());
    if !write_block(disk, geo.desc_block, &desc) {
        return None;
    }
    Some(bit as u32)
}

fn dir_lookup(disk: usize, geo: &Geometry, name: &str) -> Option<u32> {
    let mut inode = [0u8; 256];
    if !inode_read(disk, geo, ROOT_INO, &mut inode) {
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

fn dir_insert(disk: usize, geo: &Geometry, name: &str, ino: u32) -> bool {
    let mut inode = [0u8; 256];
    if !inode_read(disk, geo, ROOT_INO, &mut inode) {
        return false;
    }
    let Some((start, _len)) = first_extent_block(&inode) else {
        log::debug!("dir insert: no root extent");
        return false;
    };
    let mut block = [0u8; BLOCK];
    if !read_block(disk, start, &mut block) {
        log::debug!("dir insert: read failed");
        return false;
    }
    let need = ((8 + name.len() + 3) / 4) * 4;
    let mut offset = 0usize;
    while offset + 8 <= BLOCK {
        let rec_len = u16::from_le_bytes([block[offset + 4], block[offset + 5]]) as usize;
        if rec_len == 0 || offset + rec_len > BLOCK {
            log::debug!("dir insert: rec_len corrupt at {}", offset);
            return false;
        }
        let name_len = block[offset + 6] as usize;
        let minimal = ((8 + name_len + 3) / 4) * 4;
        if rec_len - minimal >= need {
            let new_rec = ((8 + name.len() + 3) / 4) * 4;
            block[offset + 4..offset + 6].copy_from_slice(&(minimal as u16).to_le_bytes());
            let tail = offset + minimal;
            block[tail..tail + 4].copy_from_slice(&ino.to_le_bytes());
            let tail_rec = (rec_len - minimal) as u16;
            block[tail + 4..tail + 6].copy_from_slice(&tail_rec.to_le_bytes());
            block[tail + 6] = name.len() as u8;
            block[tail + 7] = 1;
            block[tail + 8..tail + 8 + name.len()].copy_from_slice(name.as_bytes());
            let (first, second) = split_block(&block);
            return pci::write_sector(disk, (start) as u64 * 2, &first)
                && pci::write_sector(disk, (start) as u64 * 2 + 1, &second);
        }
        offset += rec_len;
    }
    false
}

fn split_block(block: &[u8; BLOCK]) -> ([u8; 512], [u8; 512]) {
    let mut first = [0u8; 512];
    let mut second = [0u8; 512];
    first.copy_from_slice(&block[..512]);
    second.copy_from_slice(&block[512..]);
    (first, second)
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
        let Some(bit) = bitmap_alloc(geo.disk, &geo, geo.inode_bitmap, 16) else {
            return false;
        };
        let ino = bit + 1;
        log::debug!("native create bit {} ino {}", bit, ino);
        let mut inode = [0u8; 256];
        inode[0..2].copy_from_slice(&0x81A4u16.to_le_bytes());
        inode[6..8].copy_from_slice(&1u16.to_le_bytes());
        inode[32..36].copy_from_slice(&EXTENTS_FL.to_le_bytes());
        inode[40] = 0x0A;
        inode[41] = 0xF3;
        inode[44] = 4;
        inode[54..56].copy_from_slice(&1u16.to_le_bytes());
        let real_ino = ino;
        let ok = inode_write(geo.disk, &geo, real_ino, &inode)
            && dir_insert(geo.disk, &geo, path, real_ino);
        if !ok {
            log::debug!("native create failed");
            return false;
        }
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

fn sb_free_blocks(disk: usize, delta: u32) -> bool {
    let mut sector = [0u8; 512];
    if !pci::read_sector(disk, 2, &mut sector) {
        return false;
    }
    let count = u32::from_le_bytes([sector[12], sector[13], sector[14], sector[15]]);
    let count = count.saturating_sub(delta);
    sector[12..16].copy_from_slice(&count.to_le_bytes());
    pci::write_sector(disk, 2, &sector)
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
        return false;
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
        return 0;
    };
    let disk = geo.disk;
    let Some(ino) = dir_lookup(disk, &geo, path) else {
        return 0;
    };
    log::debug!("native write ino {} path {}", ino, path);
    let mut inode = [0u8; 256];
    if !inode_read(disk, &geo, ino, &mut inode) {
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
                let Some(fresh) = bitmap_alloc(disk, &geo, geo.block_bitmap, 12) else {
                    break;
                };
                let fresh = fresh + geo.first_data_block;
                sb_free_blocks(disk, 1);
                let blocks_count = u32::from_le_bytes([inode[28], inode[29], inode[30], inode[31]]);
                inode[28..32].copy_from_slice(&(blocks_count + 2).to_le_bytes());
                if !extent_append(&mut inode, logical, fresh, 1) {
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
        return 0;
    }
    if !journal_commit(disk, &geo, &modified) {
        return 0;
    }
    remount();
    written
}
