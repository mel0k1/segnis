use crate::fs::{fat, initfs};

#[derive(Clone)]
pub enum FileSource {
    Initfs(usize),
    Fat { cluster: u32, size: u32 },
}

pub fn open(path: &str) -> Option<FileSource> {
    let path = path.strip_prefix('/')?;
    if let Some(rest) = path.strip_prefix("initfs/") {
        initfs::lookup(rest).map(FileSource::Initfs)
    } else if let Some(rest) = path.strip_prefix("fat/") {
        fat::lookup(rest).map(|file| FileSource::Fat {
            cluster: file.cluster,
            size: file.size,
        })
    } else {
        None
    }
}

pub fn read(source: &FileSource, offset: usize, buf: &mut [u8]) -> usize {
    match source {
        FileSource::Initfs(index) => initfs::read(*index, offset, buf),
        FileSource::Fat { cluster, size } => {
            let file = fat::File {
                cluster: *cluster,
                size: *size,
            };
            fat::read(&file, offset, buf)
        }
    }
}
