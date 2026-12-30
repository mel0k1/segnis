use spin::Mutex;

use crate::arch::pci;

const SECTOR: usize = 512;
const CHAIN_END: u32 = 0x0FFF_FFF8;

struct Geometry {
    fat_lba: u64,
    data_lba: u64,
    sectors_per_cluster: u32,
    root_cluster: u32,
}

impl Geometry {
    const fn empty() -> Self {
        Self {
            fat_lba: 0,
            data_lba: 0,
            sectors_per_cluster: 0,
            root_cluster: 0,
        }
    }
}

static GEO: Mutex<Geometry> = Mutex::new(Geometry::empty());

pub struct File {
    pub cluster: u32,
    pub size: u32,
}

pub fn init() -> bool {
    let mut mbr = [0u8; SECTOR];
    if !pci::read_sector(0, &mut mbr) || mbr[510] != 0x55 || mbr[511] != 0xAA {
        return false;
    }
    let mut part_lba = 0u64;
    for slot in 0..4 {
        let entry = &mbr[446 + slot * 16..446 + slot * 16 + 16];
        let kind = entry[4];
        if kind == 0x0B || kind == 0x0C {
            part_lba = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as u64;
            break;
        }
    }
    let mut bpb = [0u8; SECTOR];
    if part_lba == 0 && !pci::read_sector(0, &mut bpb) {
        return false;
    }
    if part_lba == 0
        && (u16::from_le_bytes([bpb[11], bpb[12]]) as usize != SECTOR
            || bpb[510] != 0x55
            || bpb[511] != 0xAA
            || &bpb[82..87] != b"FAT32")
    {
        return false;
    }
    if part_lba != 0 && !pci::read_sector(part_lba, &mut bpb) {
        return false;
    }
    if u16::from_le_bytes([bpb[11], bpb[12]]) as usize != SECTOR {
        return false;
    }
    let reserved = u16::from_le_bytes([bpb[14], bpb[15]]) as u64;
    let fat_count = bpb[16] as u64;
    let fat_size = u32::from_le_bytes([bpb[36], bpb[37], bpb[38], bpb[39]]) as u64;
    let mut geo = GEO.lock();
    geo.fat_lba = part_lba + reserved;
    geo.data_lba = part_lba + reserved + fat_count * fat_size;
    geo.sectors_per_cluster = bpb[13] as u32;
    geo.root_cluster = u32::from_le_bytes([bpb[44], bpb[45], bpb[46], bpb[47]]);
    true
}

fn next_cluster(cluster: u32) -> u32 {
    let geo = GEO.lock();
    let mut sector = [0u8; SECTOR];
    let index = cluster as u64 * 4;
    let lba = geo.fat_lba + index / SECTOR as u64;
    if !pci::read_sector(lba, &mut sector) {
        return 0;
    }
    let offset = (index % SECTOR as u64) as usize;
    u32::from_le_bytes([
        sector[offset],
        sector[offset + 1],
        sector[offset + 2],
        sector[offset + 3],
    ]) & 0x0FFF_FFFF
}

pub fn lookup(name: &str) -> Option<File> {
    let mut long_name = [0u16; 256];
    let mut long_len = 0usize;
    let root_cluster = GEO.lock().root_cluster;
    let mut cluster = root_cluster;
    for _ in 0..64 {
        if !(2..CHAIN_END).contains(&cluster) {
            break;
        }
        let sectors = GEO.lock().sectors_per_cluster as usize;
        let lba = cluster_lba(cluster);
        for sector_index in 0..sectors {
            let mut sector = [0u8; SECTOR];
            if !pci::read_sector(lba + sector_index as u64, &mut sector) {
                return None;
            }
            for slot in 0..SECTOR / 32 {
                let entry = &sector[slot * 32..slot * 32 + 32];
                let first = entry[0];
                if first == 0 {
                    return None;
                }
                if first == 0xE5 {
                    long_len = 0;
                    continue;
                }
                let attrs = entry[11];
                if attrs & 0x3F == 0x0F {
                    long_len = collect_long_name(entry, &mut long_name, long_len);
                    continue;
                }
                if attrs & 0x08 != 0 {
                    long_len = 0;
                    continue;
                }
                let file = File {
                    cluster: dir_entry_cluster(entry),
                    size: u32::from_le_bytes([entry[28], entry[29], entry[30], entry[31]]),
                };
                let matched = if long_len > 0 {
                    matches_long(&long_name[..long_len], name)
                } else {
                    matches_short(entry, name)
                };
                long_len = 0;
                if matched {
                    return Some(file);
                }
            }
        }
        cluster = next_cluster(cluster);
    }
    None
}

fn cluster_lba(cluster: u32) -> u64 {
    let geo = GEO.lock();
    geo.data_lba + (cluster as u64 - 2) * geo.sectors_per_cluster as u64
}

fn dir_entry_cluster(entry: &[u8]) -> u32 {
    let hi = u16::from_le_bytes([entry[20], entry[21]]) as u32;
    let lo = u16::from_le_bytes([entry[26], entry[27]]) as u32;
    (hi << 16) | lo
}

fn collect_long_name(entry: &[u8], buffer: &mut [u16; 256], current_len: usize) -> usize {
    let seq = (entry[0] & 0x1F) as usize;
    if seq == 0 {
        return current_len;
    }
    let base = (seq - 1) * 13;
    let mut position = base;
    for chunk in [&entry[1..11], &entry[14..26], &entry[28..32]] {
        for pair in 0..chunk.len() / 2 {
            let code = u16::from_le_bytes([chunk[pair * 2], chunk[pair * 2 + 1]]);
            if code == 0xFFFF {
                continue;
            }
            if position < 256 {
                buffer[position] = code;
            }
            position += 1;
        }
    }
    current_len.max(position)
}

fn matches_long(name: &[u16], path: &str) -> bool {
    let mut bytes = [0u8; 256];
    let mut len = 0usize;
    for &code in name.iter().take_while(|&&code| code != 0) {
        if code > 0x7F || len == 256 {
            return false;
        }
        bytes[len] = code as u8;
        len += 1;
    }
    core::str::from_utf8(&bytes[..len])
        .map(|text| text.eq_ignore_ascii_case(path))
        .unwrap_or(false)
}

fn matches_short(entry: &[u8], path: &str) -> bool {
    let mut short = [0u8; 12];
    let mut len = 0usize;
    for &byte in &entry[0..8] {
        if byte == b' ' {
            break;
        }
        short[len] = byte;
        len += 1;
    }
    if entry[8] != b' ' {
        short[len] = b'.';
        len += 1;
        for &byte in &entry[8..11] {
            if byte == b' ' {
                break;
            }
            short[len] = byte;
            len += 1;
        }
    }
    core::str::from_utf8(&short[..len])
        .map(|text| text.eq_ignore_ascii_case(path))
        .unwrap_or(false)
}

pub fn read(file: &File, offset: usize, buf: &mut [u8]) -> usize {
    let size = file.size as usize;
    if offset >= size {
        return 0;
    }
    let want = buf.len().min(size - offset);
    let mut copied = 0usize;
    let mut cluster = file.cluster;
    let mut base = 0usize;
    for _ in 0..256 {
        if copied == want {
            break;
        }
        if !(2..CHAIN_END).contains(&cluster) {
            break;
        }
        let sectors = GEO.lock().sectors_per_cluster as usize;
        let cluster_bytes = sectors * SECTOR;
        let cluster_end = base + cluster_bytes;
        if cluster_end > offset {
            let lo = offset.max(base);
            let hi = (offset + want).min(cluster_end);
            let lba = cluster_lba(cluster);
            let mut position = lo;
            while position < hi {
                let within_cluster = position - base;
                let sector_index = within_cluster / SECTOR;
                let within = within_cluster % SECTOR;
                let count = (SECTOR - within).min(hi - position);
                let mut sector = [0u8; SECTOR];
                if !pci::read_sector(lba + sector_index as u64, &mut sector) {
                    return copied;
                }
                buf[copied..copied + count].copy_from_slice(&sector[within..within + count]);
                copied += count;
                position += count;
            }
        }
        base += cluster_bytes;
        cluster = next_cluster(cluster);
    }
    copied
}
