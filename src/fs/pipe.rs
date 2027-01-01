use alloc::collections::VecDeque;
use alloc::vec::Vec;
use spin::Mutex;

use crate::task;

const CAPACITY: usize = 4096;
const EAGAIN: i64 = -11;
const EPIPE: i64 = -32;

pub struct Pipe {
    buffer: VecDeque<u8>,
    writer_open: bool,
    reader_open: bool,
}

static PIPES: Mutex<Vec<Pipe>> = Mutex::new(Vec::new());
static READERS_WQ: task::WaitQueue = task::WaitQueue::new();
static WRITERS_WQ: task::WaitQueue = task::WaitQueue::new();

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

pub fn read(id: usize, buf: &mut [u8], nonblock: bool) -> i64 {
    loop {
        let result = {
            let mut pipes = PIPES.lock();
            let Some(pipe) = pipes.get_mut(id) else {
                break -9;
            };
            if pipe.buffer.is_empty() {
                if !pipe.writer_open {
                    break 0;
                }
                if nonblock {
                    break EAGAIN;
                }
                None
            } else {
                let mut count = 0usize;
                while count < buf.len()
                    && let Some(byte) = pipe.buffer.pop_front()
                {
                    buf[count] = byte;
                    count += 1;
                }
                Some(count as i64)
            }
        };
        if let Some(count) = result {
            task::wake_queue(&WRITERS_WQ);
            break count;
        }
        task::wait_on(&READERS_WQ);
    }
}

pub fn write(id: usize, buf: &[u8], nonblock: bool) -> i64 {
    loop {
        let result = {
            let mut pipes = PIPES.lock();
            let Some(pipe) = pipes.get_mut(id) else {
                break -9;
            };
            if !pipe.reader_open {
                break EPIPE;
            }
            let free = CAPACITY - pipe.buffer.len();
            if free == 0 {
                if nonblock {
                    break EAGAIN;
                }
                None
            } else {
                let count = buf.len().min(free);
                for byte in &buf[..count] {
                    pipe.buffer.push_back(*byte);
                }
                Some(count as i64)
            }
        };
        if let Some(count) = result {
            task::wake_queue(&READERS_WQ);
            break count;
        }
        task::wait_on(&WRITERS_WQ);
    }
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
    drop(pipes);
    task::wake_queue(&READERS_WQ);
    task::wake_queue(&WRITERS_WQ);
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
