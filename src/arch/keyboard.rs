use x86_64::instructions::port::Port;

use crate::tty;

static SHIFTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn translate(scancode: u8, shift: bool) -> Option<u8> {
    let table: &[(u8, u8)] = &[
        (0x02, b'1'),
        (0x03, b'2'),
        (0x04, b'3'),
        (0x05, b'4'),
        (0x06, b'5'),
        (0x07, b'6'),
        (0x08, b'7'),
        (0x09, b'8'),
        (0x0A, b'9'),
        (0x0B, b'0'),
        (0x0C, b'-'),
        (0x0D, b'='),
        (0x0E, 0x08),
        (0x0F, b'\t'),
        (0x10, b'q'),
        (0x11, b'w'),
        (0x12, b'e'),
        (0x13, b'r'),
        (0x14, b't'),
        (0x15, b'y'),
        (0x16, b'u'),
        (0x17, b'i'),
        (0x18, b'o'),
        (0x19, b'p'),
        (0x1A, b'['),
        (0x1B, b']'),
        (0x1C, b'\n'),
        (0x1E, b'a'),
        (0x1F, b's'),
        (0x20, b'd'),
        (0x21, b'f'),
        (0x22, b'g'),
        (0x23, b'h'),
        (0x24, b'j'),
        (0x25, b'k'),
        (0x26, b'l'),
        (0x27, b';'),
        (0x28, b'\''),
        (0x29, b'`'),
        (0x2B, b'\\'),
        (0x2C, b'z'),
        (0x2D, b'x'),
        (0x2E, b'c'),
        (0x2F, b'v'),
        (0x30, b'b'),
        (0x31, b'n'),
        (0x32, b'm'),
        (0x33, b','),
        (0x34, b'.'),
        (0x35, b'/'),
        (0x39, b' '),
    ];
    let base = table.iter().find(|(code, _)| *code == scancode)?.1;
    Some(if shift {
        base.to_ascii_uppercase()
    } else {
        base
    })
}

pub fn handle() {
    let mut data = Port::new(0x60u16);
    let scancode: u8 = unsafe { data.read() };
    let release = scancode >= 0x80;
    let press = scancode & 0x7f;
    if press == 0x2A || press == 0x36 {
        SHIFTED.store(!release, core::sync::atomic::Ordering::Relaxed);
        return;
    }
    if release {
        return;
    }
    let shift = SHIFTED.load(core::sync::atomic::Ordering::Relaxed);
    if let Some(byte) = translate(press, shift) {
        tty::push_input(byte);
    }
}
