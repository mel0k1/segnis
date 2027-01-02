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
    let rip = frame.instruction_pointer.as_u64();
    let mut bytes = [0u8; 16];
    if rip < 0x8000_0000_0000 {
        let mapper = crate::mem::paging::init(crate::mem::paging::hhdm_offset());
        use x86_64::structures::paging::Translate;
        let first = rip & !0xfff;
        for index in 0..16usize {
            let va = rip + index as u64;
            let page = va & !0xfff;
            if let Some(physical) = mapper.translate_addr(VirtAddr::new(page)) {
                let base = crate::mem::paging::phys_to_virt(physical).as_u64();
                bytes[index] = unsafe { ((base + (va & 0xfff)) as *const u8).read_volatile() };
            }
        }
    }
    error!("invalid opcode at {:#x} bytes {:02x?}", rip, bytes);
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

static TICK_MAX_CYCLES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static TICK_COUNT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

pub fn tick_stats() -> (u64, u64) {
    (
        TICK_MAX_CYCLES.load(core::sync::atomic::Ordering::Relaxed),
        TICK_COUNT.load(core::sync::atomic::Ordering::Relaxed),
    )
}

extern "x86-interrupt" fn lapic_timer_handler(_frame: InterruptStackFrame) {
    let t0 = crate::arch::time::rdtsc();
    time::tick();
    task::drain_deferred();
    task::wake_timed();
    lapic::end_of_interrupt();
    task::schedule();
    let elapsed = crate::arch::time::rdtsc().wrapping_sub(t0);
    let previous = TICK_MAX_CYCLES.load(core::sync::atomic::Ordering::Relaxed);
    if elapsed > previous {
        TICK_MAX_CYCLES.store(elapsed, core::sync::atomic::Ordering::Relaxed);
    }
    TICK_COUNT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}

extern "x86-interrupt" fn ipi_reschedule_handler(_frame: InterruptStackFrame) {
    lapic::end_of_interrupt();
    task::schedule();
}

extern "x86-interrupt" fn keyboard_handler(_frame: InterruptStackFrame) {
    keyboard::handle();
    pic::end_of_interrupt();
}
