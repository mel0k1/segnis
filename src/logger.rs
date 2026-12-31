use core::fmt::Write;

use log::{Level, LevelFilter, Metadata, Record};

use crate::serial;

static LOGGER: Logger = Logger;

const BUFFER_SIZE: usize = 192;

struct Logger;

struct Buffer {
    bytes: [u8; BUFFER_SIZE],
    len: usize,
}

impl Buffer {
    const fn new() -> Self {
        Self {
            bytes: [0; BUFFER_SIZE],
            len: 0,
        }
    }

    fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl Write for Buffer {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for byte in text.bytes() {
            if self.len < BUFFER_SIZE {
                self.bytes[self.len] = byte;
                self.len += 1;
            }
        }
        Ok(())
    }
}

impl log::Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Info
    }

    fn log(&self, record: &Record) {
        let mut buffer = Buffer::new();
        let _ = writeln!(
            buffer,
            "[{:>5}] {}: {}",
            record.level(),
            record.target(),
            record.args()
        );
        serial::write_bytes(buffer.as_slice());
    }

    fn flush(&self) {}
}

pub fn init() {
    log::set_logger(&LOGGER).expect("logger already set");
    log::set_max_level(LevelFilter::Debug);
}
