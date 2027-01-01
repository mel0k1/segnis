use core::ptr;

use limine::framebuffer::Framebuffer;
use noto_sans_mono_bitmap::{FontWeight, RasterHeight, get_raster, get_raster_width};
use spin::Mutex;
use x86_64::instructions::interrupts;

const FONT_WEIGHT: FontWeight = FontWeight::Regular;
const FONT_HEIGHT: RasterHeight = RasterHeight::Size16;
const FG: u32 = 0x00d8d8d8;
const BG: u32 = 0x00000000;

struct Screen {
    base: *mut u8,
    pitch: usize,
    width: usize,
    height: usize,
    cell_w: usize,
    cell_h: usize,
    cols: usize,
    rows: usize,
    col: usize,
    row: usize,
}

unsafe impl Send for Screen {}

static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

pub fn init(framebuffer: &Framebuffer) {
    if framebuffer.bpp < 32 {
        return;
    }
    let cell_w = get_raster_width(FONT_WEIGHT, FONT_HEIGHT);
    let cell_h = FONT_HEIGHT.val();
    let width = framebuffer.width as usize;
    let height = framebuffer.height as usize;
    let screen = Screen {
        base: framebuffer.address().cast::<u8>(),
        pitch: framebuffer.pitch as usize,
        width,
        height,
        cell_w,
        cell_h,
        cols: width / cell_w,
        rows: height / cell_h,
        col: 0,
        row: 0,
    };
    *SCREEN.lock() = Some(screen);
}

impl Screen {
    fn pixel(&mut self, x: usize, y: usize, color: u32) {
        if x >= self.width || y >= self.height {
            return;
        }
        let offset = y * self.pitch + x * 4;
        unsafe { self.base.add(offset).cast::<u32>().write_volatile(color) };
    }

    fn clear_cell(&mut self) {
        let x0 = self.col * self.cell_w;
        let y0 = self.row * self.cell_h;
        for y in y0..y0 + self.cell_h {
            for x in x0..x0 + self.cell_w {
                self.pixel(x, y, BG);
            }
        }
    }

    fn clear_row_area(&mut self, cell_row: usize) {
        for y in cell_row * self.cell_h..(cell_row + 1) * self.cell_h {
            for x in 0..self.width {
                self.pixel(x, y, BG);
            }
        }
    }

    fn scroll(&mut self) {
        let shift = self.pitch;
        let count = (self.rows - 1) * self.cell_h * self.pitch;
        unsafe { ptr::copy(self.base, self.base.add(shift), count) };
        self.clear_row_area(self.rows - 1);
    }

    fn newline(&mut self) {
        self.col = 0;
        self.row += 1;
        if self.row >= self.rows {
            self.scroll();
            self.row = self.rows - 1;
        }
    }

    fn draw(&mut self, c: char) {
        let raster = get_raster(c, FONT_WEIGHT, FONT_HEIGHT)
            .or_else(|| get_raster('?', FONT_WEIGHT, FONT_HEIGHT));
        let Some(raster) = raster else {
            return;
        };
        let x0 = self.col * self.cell_w;
        let y0 = self.row * self.cell_h;
        for (row, line) in raster.raster().iter().enumerate() {
            for (col, intensity) in line.iter().enumerate() {
                let color = if *intensity > 127 { FG } else { BG };
                self.pixel(x0 + col, y0 + row, color);
            }
        }
        self.col += 1;
    }

    fn put(&mut self, byte: u8) {
        match byte {
            b'\n' => self.newline(),
            b'\r' => self.col = 0,
            0x08 => {
                if self.col > 0 {
                    self.col -= 1;
                    self.clear_cell();
                }
            }
            byte => {
                let c = byte as char;
                if c == ' ' || c.is_ascii_graphic() {
                    self.draw(c);
                } else {
                    self.draw('?');
                }
                if self.col >= self.cols {
                    self.newline();
                }
            }
        }
    }
}

pub fn write_byte(byte: u8) {
    interrupts::without_interrupts(|| {
        if let Some(screen) = SCREEN.lock().as_mut() {
            screen.put(byte);
        }
    });
}

pub fn write_str(text: &str) {
    for byte in text.bytes() {
        write_byte(byte);
    }
}

struct Input {
    bytes: [u8; 256],
    read_index: usize,
    write_index: usize,
}

impl Input {
    const fn new() -> Self {
        Self {
            bytes: [0; 256],
            read_index: 0,
            write_index: 0,
        }
    }

    fn push(&mut self, byte: u8) {
        let next = (self.write_index + 1) % self.bytes.len();
        if next == self.read_index {
            return;
        }
        self.bytes[self.write_index] = byte;
        self.write_index = next;
    }

    fn pop(&mut self) -> Option<u8> {
        if self.read_index == self.write_index {
            return None;
        }
        let byte = self.bytes[self.read_index];
        self.read_index = (self.read_index + 1) % self.bytes.len();
        Some(byte)
    }
}

static INPUT: Mutex<Input> = Mutex::new(Input::new());

pub fn push_input(byte: u8) {
    INPUT.lock().push(byte);
}

pub fn has_input() -> bool {
    let input = INPUT.lock();
    input.read_index != input.write_index
}

pub fn read(buf: &mut [u8]) -> usize {
    let mut input = INPUT.lock();
    let mut count = 0usize;
    while count < buf.len()
        && let Some(byte) = input.pop()
    {
        buf[count] = byte;
        count += 1;
    }
    count
}

pub fn write_bytes(bytes: &[u8]) {
    for byte in bytes {
        write_byte(*byte);
    }
}
