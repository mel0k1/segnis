use smoltcp::iface::SocketHandle;

use crate::fs::{fat, initfs};

#[derive(Clone)]
pub enum FileSource {
    Initfs(usize),
    Fat {
        cluster: u32,
        size: u32,
        dir_lba: u64,
        dir_slot: usize,
    },
    Tty,
    Udp(SocketHandle),
}

pub fn open(path: &str, create: bool) -> Option<FileSource> {
    let path = path.strip_prefix('/')?;
    if let Some(rest) = path.strip_prefix("initfs/") {
        initfs::lookup(rest).map(FileSource::Initfs)
    } else if let Some(rest) = path.strip_prefix("fat/") {
        if let Some(file) = fat::lookup(rest) {
            return Some(FileSource::Fat {
                cluster: file.cluster,
                size: file.size,
                dir_lba: file.dir_lba,
                dir_slot: file.dir_slot,
            });
        }
        if create {
            let file = fat::create(rest)?;
            return Some(FileSource::Fat {
                cluster: file.cluster,
                size: file.size,
                dir_lba: file.dir_lba,
                dir_slot: file.dir_slot,
            });
        }
        None
    } else if path == "dev/tty" {
        Some(FileSource::Tty)
    } else {
        None
    }
}

pub fn read(source: &FileSource, offset: usize, buf: &mut [u8]) -> usize {
    match source {
        FileSource::Initfs(index) => initfs::read(*index, offset, buf),
        FileSource::Fat {
            cluster,
            size,
            dir_lba,
            dir_slot,
        } => {
            let file = fat::File {
                cluster: *cluster,
                size: *size,
                dir_lba: *dir_lba,
                dir_slot: *dir_slot,
            };
            fat::read(&file, offset, buf)
        }
        FileSource::Tty => crate::tty::read(buf),
        FileSource::Udp(_) => 0,
    }
}

pub fn write(source: &mut FileSource, offset: usize, buf: &[u8]) -> usize {
    match source {
        FileSource::Tty => {
            crate::tty::write_bytes(buf);
            crate::serial::write_bytes(buf);
            buf.len()
        }
        FileSource::Fat {
            cluster,
            size,
            dir_lba,
            dir_slot,
        } => {
            let mut file = fat::File {
                cluster: *cluster,
                size: *size,
                dir_lba: *dir_lba,
                dir_slot: *dir_slot,
            };
            let written = fat::write(&mut file, offset, buf);
            *cluster = file.cluster;
            *size = file.size;
            written
        }
        _ => 0,
    }
}

pub fn close(source: &FileSource) {
    if let FileSource::Udp(handle) = source {
        crate::net::remove_socket(*handle);
    }
}
