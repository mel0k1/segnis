use log::{error, info};
use spin::once::Once;
use x86_64::VirtAddr;
use x86_64::structures::idt::{InterruptDescriptorTable, InterruptStackFrame};

use crate::arch::{gdt, keyboard, lapic, percpu, pfault, pic, qemu_exit, time};
use crate::task;

static TABLE: Once<InterruptDescriptorTable> = Once::new();

pub fn init() {
    build_once();
    load_local();
}

pub fn load_local() {
    build_once();
    TABLE.get().expect("idt missing").load();
}

fn build_once() {
    if TABLE.is_completed() {
        return;
    }
    TABLE.call_once(|| {
        let mut table = InterruptDescriptorTable::new();
        table.breakpoint.set_handler_fn(breakpoint_handler);
        table.overflow.set_handler_fn(overflow_handler);
        table.invalid_opcode.set_handler_fn(invalid_opcode_handler);
        table
            .general_protection_fault
            .set_handler_fn(general_protection_handler);
        unsafe {
            table
                .page_fault
                .set_handler_addr(VirtAddr::new(pfault::pfault_entry()));
        }
        unsafe {
            table
                .double_fault
                .set_handler_fn(double_fault_handler)
                .set_stack_index(gdt::DOUBLE_FAULT_IST_INDEX);
        }
        let vectors = table.slice_mut(0x20..=0x21);
        vectors[0].set_handler_fn(pit_timer_handler);
        vectors[1].set_handler_fn(keyboard_handler);
        table.slice_mut(0x30..=0x30)[0].set_handler_fn(lapic_timer_handler);
        table.slice_mut(0x40..=0x40)[0].set_handler_fn(ipi_reschedule_handler);
        table
    });
}

extern "x86-interrupt" fn breakpoint_handler(frame: InterruptStackFrame) {
    info!("breakpoint at {:#x}", frame.instruction_pointer.as_u64());
}

extern "x86-interrupt" fn overflow_handler(frame: InterruptStackFrame) {
    error!("overflow at {:#x}", frame.instruction_pointer.as_u64());
    qemu_exit(0);
}

extern "x86-interrupt" fn invalid_opcode_handler(frame: InterruptStackFrame) {
    error!(
        "invalid opcode at {:#x}",
        frame.instruction_pointer.as_u64()
    );
    qemu_exit(0);
}

extern "x86-interrupt" fn general_protection_handler(frame: InterruptStackFrame, code: u64) {
    error!(
        "general protection fault at {:#x} code {:#x}",
        frame.instruction_pointer.as_u64(),
        code
    );
    qemu_exit(0);
}

static EARLY_BOOT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

pub fn early_boot_done() {
    EARLY_BOOT.store(false, core::sync::atomic::Ordering::Relaxed);
}

pub fn kernel_fault_log(rip: u64, cs: u64, address: u64, err: u64) {
    if EARLY_BOOT.load(core::sync::atomic::Ordering::Relaxed) {
        error!(
            "early fault at {:#x} from {:#x} cs {:#x} err {:#x}",
            address, rip, cs, err
        );
        qemu_exit(0);
    }
    let cpu = percpu::current();
    error!(
        "kernel page fault cpu {} at {:#x} from {:#x} cs {:#x} err {:#x} kernel_rsp {:#x} running {:?} pte {}",
        cpu.id,
        address,
        rip,
        cs,
        err,
        cpu.kernel_rsp,
        cpu.sched.running,
        crate::mem::aspace::describe_pte(address)
    );
    loop {
        unsafe { core::arch::asm!("sti", "hlt") }
    }
}

extern "x86-interrupt" fn double_fault_handler(frame: InterruptStackFrame, code: u64) -> ! {
    error!(
        "double fault at {:#x} code {:#x}",
        frame.instruction_pointer.as_u64(),
        code
    );
    qemu_exit(0);
}

extern "x86-interrupt" fn pit_timer_handler(_frame: InterruptStackFrame) {
    time::tick();
    task::wake_timed();
    pic::end_of_interrupt();
}

extern "x86-interrupt" fn lapic_timer_handler(_frame: InterruptStackFrame) {
    time::tick();
    task::drain_deferred();
    task::wake_timed();
    lapic::end_of_interrupt();
    task::schedule();
}

extern "x86-interrupt" fn ipi_reschedule_handler(_frame: InterruptStackFrame) {
    lapic::end_of_interrupt();
    task::schedule();
}

extern "x86-interrupt" fn keyboard_handler(_frame: InterruptStackFrame) {
    keyboard::handle();
    pic::end_of_interrupt();
}
