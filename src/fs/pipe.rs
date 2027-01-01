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
    readers: Vec<usize>,
    writers: Vec<usize>,
}

static PIPES: Mutex<Vec<Pipe>> = Mutex::new(Vec::new());

pub fn create() -> (usize, usize) {
    let mut pipes = PIPES.lock();
    let id = pipes.len();
    pipes.push(Pipe {
        buffer: VecDeque::new(),
        writer_open: true,
        reader_open: true,
        readers: Vec::new(),
        writers: Vec::new(),
    });
    (id, id)
}

pub fn read(id: usize, buf: &mut [u8], _nonblock: bool) -> i64 {
    loop {
        let me = crate::task::current_handle();
        let decision = {
            let mut pipes = PIPES.lock();
            let Some(pipe) = pipes.get_mut(id) else {
                break -9;
            };
            if pipe.buffer.is_empty() {
                if !pipe.writer_open {
                    break 0;
                }
                if !pipe.readers.iter().any(|task| *task == me) {
                    pipe.readers.push(me);
                }
                crate::task::set_blocked(me, true);
                None
            } else {
                pipe.readers.retain(|task| *task != me);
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
        if let Some(count) = decision {
            break count;
        }
        crate::task::park_current();
    }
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
    let woken: Vec<usize> = pipe.readers.drain(..).collect();
    drop(pipes);
    for handle in woken {
        crate::task::wake_task(handle);
    }
    count as i64
}

pub fn close(id: usize, write_end: bool) {
    let woken: Vec<usize>;
    {
        let mut pipes = PIPES.lock();
        let Some(pipe) = pipes.get_mut(id) else {
            return;
        };
        if write_end {
            pipe.writer_open = false;
            woken = pipe.readers.drain(..).collect();
        } else {
            pipe.reader_open = false;
            woken = pipe.writers.drain(..).collect();
        }
    }
    for handle in woken {
        crate::task::wake_task(handle);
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
