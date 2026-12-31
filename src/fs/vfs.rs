use alloc::string::String;
use smoltcp::iface::SocketHandle;

use crate::fs::{ext4, fat, initfs, pipe};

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
    Ext4(String),
    PipeRead(usize),
    PipeWrite(usize),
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
    } else if let Some(rest) = path.strip_prefix("ext4/") {
        if ext4::exists(rest) || (create && ext4::ensure(rest)) {
            Some(FileSource::Ext4(String::from(rest)))
        } else {
            None
        }
    } else if path == "dev/tty" {
        Some(FileSource::Tty)
    } else {
        None
    }
}

pub fn read(source: &FileSource, offset: usize, buf: &mut [u8]) -> i64 {
    match source {
        FileSource::Initfs(index) => initfs::read(*index, offset, buf) as i64,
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
            fat::read(&file, offset, buf) as i64
        }
        FileSource::Tty => crate::tty::read(buf) as i64,
        FileSource::Udp(_) => 0,
        FileSource::Ext4(path) => ext4::read(path, offset as u64, buf) as i64,
        FileSource::PipeRead(id) => pipe::read(*id, buf),
        FileSource::PipeWrite(_) => 0,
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
        FileSource::Ext4(path) => ext4::write(path, offset as u64, buf),
        FileSource::PipeWrite(id) => pipe::write(*id, buf).max(0) as usize,
        _ => 0,
    }
}

pub fn size(source: &FileSource) -> Option<u64> {
    match source {
        FileSource::Initfs(index) => Some(initfs::data(*index).len() as u64),
        FileSource::Fat { size, .. } => Some(*size as u64),
        FileSource::Ext4(path) => ext4::size(path),
        _ => None,
    }
}

pub fn truncate(source: &mut FileSource) {
    match source {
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
            fat::truncate(&mut file);
            *size = file.size;
        }
        FileSource::Ext4(path) => ext4::truncate(path),
        _ => {}
    }
}

pub fn close(source: &FileSource) {
    match source {
        FileSource::Udp(handle) => crate::net::remove_socket(*handle),
        FileSource::PipeRead(id) => pipe::close(*id, false),
        FileSource::PipeWrite(id) => pipe::close(*id, true),
        _ => {}
    }
}
