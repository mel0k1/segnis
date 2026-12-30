pub struct File {
    pub name: &'static str,
    pub data: &'static [u8],
}

static FILES: [File; 2] = [
    File {
        name: "hello.txt",
        data: b"hello from initfs\n",
    },
    File {
        name: "message.txt",
        data: b"the segnis kernel ships a tiny initfs\n",
    },
];

pub fn lookup(name: &str) -> Option<usize> {
    FILES.iter().position(|file| file.name == name)
}

pub fn read(index: usize, offset: usize, buf: &mut [u8]) -> usize {
    let Some(file) = FILES.get(index) else {
        return 0;
    };
    if offset >= file.data.len() {
        return 0;
    }
    let available = file.data.len() - offset;
    let count = buf.len().min(available);
    buf[..count].copy_from_slice(&file.data[offset..offset + count]);
    count
}
