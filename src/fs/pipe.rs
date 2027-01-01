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

pub fn read(id: usize, buf: &mut [u8], _nonblock: bool) -> i64 {
    let mut pipes = PIPES.lock();
    let Some(pipe) = pipes.get_mut(id) else {
        return -9;
    };
    if pipe.buffer.is_empty() {
        return if pipe.writer_open { EAGAIN } else { 0 };
    }
    let mut count = 0usize;
    while count < buf.len()
        && let Some(byte) = pipe.buffer.pop_front()
    {
        buf[count] = byte;
        count += 1;
    }
    count as i64
}

pub fn write(id: usize, buf: &[u8], _nonblock: bool) -> i64 {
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

pub fn has_data(id: usize) -> bool {
    let pipes = PIPES.lock();
    pipes.get(id).is_some_and(|pipe| !pipe.buffer.is_empty())
}

pub fn has_space(id: usize) -> bool {
    let pipes = PIPES.lock();
    pipes
        .get(id)
        .is_some_and(|pipe| pipe.buffer.len() < CAPACITY)
}

pub fn writer_open(id: usize) -> bool {
    let pipes = PIPES.lock();
    pipes.get(id).is_some_and(|pipe| pipe.writer_open)
}

pub fn reader_open(id: usize) -> bool {
    let pipes = PIPES.lock();
    pipes.get(id).is_some_and(|pipe| pipe.reader_open)
}
