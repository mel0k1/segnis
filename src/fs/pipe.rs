use alloc::collections::VecDeque;
use alloc::vec::Vec;
use spin::Mutex;

const CAPACITY: usize = 4096;
const EAGAIN: i64 = -11;
const EPIPE: i64 = -32;

pub struct Pipe {
    buffer: VecDeque<u8>,
    writer_open: bool,
    reader_open: bool,
}

static PIPES: Mutex<Vec<Pipe>> = Mutex::new(Vec::new());

pub fn create() -> (usize, usize) {
    let mut pipes = PIPES.lock();
    let id = pipes.len();
    pipes.push(Pipe {
        buffer: VecDeque::new(),
        writer_open: true,
        reader_open: true,
    });
    (id, id)
}

pub fn read(id: usize, buf: &mut [u8]) -> i64 {
    let mut pipes = PIPES.lock();
    let Some(pipe) = pipes.get_mut(id) else {
        return -9;
    };
    if pipe.buffer.is_empty() {
        let result = if pipe.writer_open { EAGAIN } else { 0 };
        log::debug!("pipe read id {} empty -> {}", id, result);
        return result;
    }
    let mut count = 0usize;
    while count < buf.len()
        && let Some(byte) = pipe.buffer.pop_front()
    {
        buf[count] = byte;
        count += 1;
    }
    log::debug!(
        "pipe read id {} empty {} writer {} -> {}",
        id,
        pipe.buffer.is_empty(),
        pipe.writer_open,
        count
    );
    count as i64
}

pub fn write(id: usize, buf: &[u8]) -> i64 {
    let mut pipes = PIPES.lock();
    let Some(pipe) = pipes.get_mut(id) else {
        return -9;
    };
    if !pipe.reader_open {
        return EPIPE;
    }
    let free = CAPACITY - pipe.buffer.len();
    if free == 0 {
        return EAGAIN;
    }
    let count = buf.len().min(free);
    for byte in &buf[..count] {
        pipe.buffer.push_back(*byte);
    }
    count as i64
}

pub fn close(id: usize, write_end: bool) {
    let mut pipes = PIPES.lock();
    if let Some(pipe) = pipes.get_mut(id) {
        if write_end {
            pipe.writer_open = false;
        } else {
            pipe.reader_open = false;
        }
    }
}
