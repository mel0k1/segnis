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
use core::mem::size_of;

use x86_64::VirtAddr;
use x86_64::instructions::port::Port;

pub const STACK_SIZE: usize = 65536;

#[repr(align(4096))]
pub struct Stack<const N: usize>(pub [u8; N]);

pub fn stack_top<const N: usize>(stack: &Stack<N>) -> VirtAddr {
    let base = core::ptr::from_ref(stack).cast::<u8>();
    VirtAddr::from_ptr(unsafe { base.add(size_of::<Stack<N>>()) })
}

pub fn qemu_exit(code: u8) -> ! {
    let mut port = Port::new(0xf4u16);
    unsafe { port.write(code) };
    loop {
        unsafe { asm!("hlt") }
    }
}
