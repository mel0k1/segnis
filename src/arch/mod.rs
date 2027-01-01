pub mod cmos;
pub mod gdt;
pub mod hal;
pub mod idt;
pub mod keyboard;
pub mod lapic;
pub mod madt;
pub mod mmio;
pub mod pci;
pub mod percpu;
pub mod pfault;
pub mod pic;
pub mod pit;
pub mod smp;
pub mod syscall;
pub mod time;
pub mod vdso;

use core::arch::asm;

use x86_64::instructions::port::Port;

pub fn qemu_exit(code: u8) -> ! {
    let mut port = Port::new(0xf4u16);
    unsafe { port.write(code) };
    loop {
        unsafe { asm!("hlt") }
    }
}
