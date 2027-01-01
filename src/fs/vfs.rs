use alloc::string::String;
use smoltcp::iface::SocketHandle;

use crate::fs::{ext4, fat, initfs, pipe, timerfd};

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
    Dir(String),
    Timer(usize),
    Epoll(usize),
    Proc(u8),
    Dev(u8),
    Tcp(smoltcp::iface::SocketHandle),
    Unix(usize),
}

#[derive(Clone, Copy)]
pub struct StatInfo {
    pub ino: u64,
    pub mode: u16,
    pub nlink: u32,
    pub size: u64,
}

pub fn resolve(cwd: &str, path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    if path.starts_with('/') {
        return Some(String::from(path));
    }
    if cwd.is_empty() {
        Some(alloc::format!("/{}", path))
    } else {
        Some(alloc::format!("/{}/{}", cwd, path))
    }
}

fn ext4_redirect(path: &str) -> Option<String> {
    if path == "lib"
        || path.starts_with("lib/")
        || path == "usr/lib"
        || path.starts_with("usr/lib/")
    {
        return Some(alloc::format!("ext4/{}", path));
    }
    None
}

pub fn is_dir(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    if let Some(redirect) = ext4_redirect(rest) {
        return is_dir(&alloc::format!("/{}", redirect));
    }
    if rest.is_empty() {
        return true;
    }
    if let Some(sub) = rest.strip_prefix("ext4/") {
        return !sub.is_empty() && ext4::is_dir(sub);
    }
    matches!(
        rest,
        "initfs" | "fat" | "ext4" | "dev" | "proc" | "proc/self"
    )
}

pub fn stat(path: &str) -> Option<StatInfo> {
    let rest = path.strip_prefix('/')?;
    if rest.is_empty() {
        return Some(StatInfo {
            ino: 1,
            mode: 0x41ED,
            nlink: 1,
            size: 0,
        });
    }
    if let Some(redirect) = ext4_redirect(rest) {
        return stat(&alloc::format!("/{}", redirect));
    }
    if rest == "dev/tty" {
        return Some(StatInfo {
            ino: 2,
            mode: 0x21B6,
            nlink: 1,
            size: 0,
        });
    }
    if let Some(sub) = rest.strip_prefix("ext4/") {
        if sub.is_empty() {
            return Some(StatInfo {
                ino: 3,
                mode: 0x41ED,
                nlink: 3,
                size: 0,
            });
        }
        return ext4::stat(sub);
    }
    if let Some(sub) = rest.strip_prefix("fat/") {
        if sub.is_empty() {
            return Some(StatInfo {
                ino: 4,
                mode: 0x41ED,
                nlink: 1,
                size: 0,
            });
        }
        let file = fat::lookup(sub)?;
        return Some(StatInfo {
            ino: file.cluster as u64,
            mode: 0x81A4,
            nlink: 1,
            size: file.size as u64,
        });
    }
    if let Some(sub) = rest.strip_prefix("initfs/") {
        let index = initfs::lookup(sub)?;
        return Some(StatInfo {
            ino: index as u64 + 10,
            mode: 0x81A4,
            nlink: 1,
            size: initfs::data(index).len() as u64,
        });
    }
    if let Some(sub) = rest.strip_prefix("proc/") {
        let kind = match sub {
            "meminfo" => 1u8,
            "self/cmdline" => 2,
            "self/maps" => 3,
            "self/exe" => 4,
            _ => 0,
        };
        if kind == 0 {
            return None;
        }
        return Some(StatInfo {
            ino: kind as u64 + 40,
            mode: 0x81A4,
            nlink: 1,
            size: crate::process::procfs_size(kind),
        });
    }
    if matches!(rest, "dev/null" | "dev/zero" | "dev/random" | "dev/urandom") {
        return Some(StatInfo {
            ino: 30 + (rest.len() as u64),
            mode: 0x21B6,
            nlink: 1,
            size: 0,
        });
    }
    if matches!(rest, "proc" | "proc/self") {
        return Some(StatInfo {
            ino: 9,
            mode: 0x41ED,
            nlink: 1,
            size: 0,
        });
    }
    if matches!(rest, "initfs" | "fat" | "ext4" | "dev") {
        return Some(StatInfo {
            ino: match rest {
                "initfs" => 5,
                "fat" => 4,
                "ext4" => 3,
                _ => 6,
            },
            mode: 0x41ED,
            nlink: 1,
            size: 0,
        });
    }
    None
}

pub fn list_dir(path: &str) -> Option<alloc::vec::Vec<(alloc::string::String, u64, bool)>> {
    let rest = path.strip_prefix('/')?;
    if let Some(redirect) = ext4_redirect(rest) {
        return list_dir(&alloc::format!("/{}", redirect));
    }
    if rest.is_empty() {
        return Some(alloc::vec![
            (alloc::string::String::from("initfs"), 5, true),
            (alloc::string::String::from("fat"), 4, true),
            (alloc::string::String::from("ext4"), 3, true),
            (alloc::string::String::from("dev"), 6, true),
        ]);
    }
    if rest == "initfs" {
        return Some(
            initfs::list()
                .iter()
                .enumerate()
                .map(|(index, name)| (alloc::string::String::from(*name), index as u64 + 10, false))
                .collect(),
        );
    }
    if rest == "fat" {
        return fat::list();
    }
    if rest == "ext4" {
        return ext4::list("");
    }
    if let Some(sub) = rest.strip_prefix("ext4/") {
        return ext4::list(sub);
    }
    None
}

pub fn mkdir(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    if let Some(sub) = rest.strip_prefix("ext4/") {
        return ext4::native_mkdir(sub);
    }
    false
}

pub fn unlink(path: &str, remove_dir: bool) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    if let Some(sub) = rest.strip_prefix("ext4/") {
        return ext4::native_unlink(sub, remove_dir);
    }
    false
}

pub fn rename(old_path: &str, new_path: &str) -> bool {
    let Some(old_rest) = old_path.strip_prefix('/') else {
        return false;
    };
    let Some(new_rest) = new_path.strip_prefix('/') else {
        return false;
    };
    if let (Some(old_sub), Some(new_sub)) = (
        old_rest.strip_prefix("ext4/"),
        new_rest.strip_prefix("ext4/"),
    ) {
        return ext4::native_rename(old_sub, new_sub);
    }
    false
}

pub fn stat_source(source: &FileSource) -> Option<StatInfo> {
    match source {
        FileSource::Initfs(index) => Some(StatInfo {
            ino: *index as u64 + 10,
            mode: 0x81A4,
            nlink: 1,
            size: initfs::data(*index).len() as u64,
        }),
        FileSource::Fat { cluster, size, .. } => Some(StatInfo {
            ino: *cluster as u64,
            mode: 0x81A4,
            nlink: 1,
            size: *size as u64,
        }),
        FileSource::Ext4(path) => ext4::stat(path),
        FileSource::Dir(path) => stat(path),
        FileSource::Tty => Some(StatInfo {
            ino: 2,
            mode: 0x21B6,
            nlink: 1,
            size: 0,
        }),
        FileSource::Proc(kind) => Some(StatInfo {
            ino: *kind as u64 + 40,
            mode: 0x81A4,
            nlink: 1,
            size: crate::process::procfs_size(*kind),
        }),
        FileSource::Dev(_) => Some(StatInfo {
            ino: 35,
            mode: 0x21B6,
            nlink: 1,
            size: 0,
        }),
        _ => None,
    }
}

pub fn open(path: &str, create: bool) -> Option<FileSource> {
    let path = path.strip_prefix('/')?;
    if path.is_empty() {
        return Some(FileSource::Dir(String::from("/")));
    }
    if let Some(redirect) = ext4_redirect(path) {
        return open(&alloc::format!("/{}", redirect), create);
    }
    if path == "dev" {
        return Some(FileSource::Dir(String::from("/dev")));
    }
    if path == "proc" {
        return Some(FileSource::Dir(String::from("/proc")));
    }
    if path == "proc/self" {
        return Some(FileSource::Dir(String::from("/proc/self")));
    }
    if path == "initfs" {
        return Some(FileSource::Dir(String::from("/initfs")));
    }
    if path == "fat" {
        return Some(FileSource::Dir(String::from("/fat")));
    }
    if path == "ext4" {
        return Some(FileSource::Dir(String::from("/ext4")));
    }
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
        if ext4::is_dir(rest) {
            return Some(FileSource::Dir(String::from(path)));
        }
        if ext4::exists(rest) || (create && ext4::ensure(rest)) {
            Some(FileSource::Ext4(String::from(rest)))
        } else {
            None
        }
    } else if let Some(rest) = path.strip_prefix("proc/") {
        match rest {
            "meminfo" => Some(FileSource::Proc(1)),
            "self/cmdline" => Some(FileSource::Proc(2)),
            "self/maps" => Some(FileSource::Proc(3)),
            "self/exe" => Some(FileSource::Proc(4)),
            _ => None,
        }
    } else if let Some(rest) = path.strip_prefix("dev/") {
        match rest {
            "tty" => Some(FileSource::Tty),
            "null" => Some(FileSource::Dev(1)),
            "zero" => Some(FileSource::Dev(2)),
            "random" => Some(FileSource::Dev(3)),
            "urandom" => Some(FileSource::Dev(4)),
            _ => None,
        }
    } else {
        None
    }
}

pub fn read(source: &FileSource, offset: usize, buf: &mut [u8], nonblock: bool) -> i64 {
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
        FileSource::Dir(_) => 0,
        FileSource::Timer(id) => timerfd::read(*id, buf),
        FileSource::Ext4(path) => ext4::read(path, offset as u64, buf) as i64,
        FileSource::PipeRead(id) => pipe::read(*id, buf, nonblock),
        FileSource::Epoll(_) => 0,
        FileSource::PipeWrite(_) => 0,
        FileSource::Proc(kind) => {
            let Some(content) = crate::process::procfs_content(*kind) else {
                return 0;
            };
            if offset >= content.len() {
                return 0;
            }
            let count = buf.len().min(content.len() - offset);
            buf[..count].copy_from_slice(&content[offset..offset + count]);
            count as i64
        }
        FileSource::Dev(1) => 0,
        FileSource::Dev(2) => {
            buf.fill(0);
            buf.len() as i64
        }
        FileSource::Dev(3) | FileSource::Dev(4) => {
            let mut seed = crate::arch::time::rand_u64();
            for byte in buf.iter_mut() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *byte = (seed >> 24) as u8;
            }
            buf.len() as i64
        }
        FileSource::Dev(_) => 0,
        FileSource::Tcp(_) => 0,
        FileSource::Unix(id) => crate::fs::unix::read(*id, offset, buf, nonblock),
    }
}

pub fn write(source: &mut FileSource, offset: usize, buf: &[u8], nonblock: bool) -> usize {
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
        FileSource::PipeWrite(id) => pipe::write(*id, buf, nonblock).max(0) as usize,
        FileSource::Dev(1) | FileSource::Dev(2) | FileSource::Dev(3) | FileSource::Dev(4) => {
            buf.len()
        }
        FileSource::Tcp(_) => 0,
        FileSource::Unix(id) => crate::fs::unix::write(*id, buf),
        _ => 0,
    }
}

pub fn size(source: &FileSource) -> Option<u64> {
    match source {
        FileSource::Initfs(index) => Some(initfs::data(*index).len() as u64),
        FileSource::Fat { size, .. } => Some(*size as u64),
        FileSource::Ext4(path) => ext4::size(path),
        FileSource::Proc(kind) => Some(crate::process::procfs_size(*kind)),
        FileSource::Dev(_) => Some(0),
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
