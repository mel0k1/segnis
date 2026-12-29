use spin::Mutex;
use uart_16550::SerialPort;
use x86_64::instructions::interrupts;

static PORT: Mutex<Option<SerialPort>> = Mutex::new(None);

pub fn init() {
    let mut port = unsafe { SerialPort::new(0x3f8) };
    port.init();
    *PORT.lock() = Some(port);
}

pub fn write_bytes(bytes: &[u8]) {
    interrupts::without_interrupts(|| {
        let mut guard = PORT.lock();
        if let Some(port) = guard.as_mut() {
            for byte in bytes {
                port.send(*byte);
            }
        }
    });
}
