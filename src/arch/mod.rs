pub mod gdt;
pub mod idt;
pub mod keyboard;
pub mod lapic;
pub mod madt;
pub mod percpu;
pub mod pic;
pub mod pit;
pub mod smp;
pub mod syscall;
pub mod time;

use core::arch::asm;

use x86_64::instructions::port::Port;

pub fn qemu_exit(code: u8) -> ! {
    let mut port = Port::new(0xf4u16);
    unsafe { port.write(code) };
    loop {
        unsafe { asm!("hlt") }
    }
}
