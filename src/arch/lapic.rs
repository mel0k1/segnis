use core::hint::spin_loop;
use core::sync::atomic::{AtomicU64, Ordering};

use log::info;
use spin::once::Once;
use x86_64::PhysAddr;
use x86_64::VirtAddr;
use x86_64::instructions::interrupts;
use x86_64::registers::model_specific::Msr;
use x86_64::structures::paging::{
    Mapper, OffsetPageTable, Page, PageTableFlags, PhysFrame, Size4KiB, Translate,
};

use crate::arch::time::{TICK_HZ, ticks};
use crate::mem::frame::Adapter;

const APIC_BASE_MSR: u32 = 0x1b;
const LAPIC_VIRT: u64 = 0xffff_c000_0000_0000;
const TIMER_VECTOR: u8 = 0x30;
const DIVIDE_BY_16: u32 = 0b1011;
const BASE_ENABLE: u64 = 1 << 11;
const X2APIC_MODE: u64 = 1 << 10;
const SVR_ENABLE: u32 = 1 << 8;
const LVT_MASK: u32 = 1 << 16;
const LVT_PERIODIC: u32 = 1 << 17;
const OFF_SVR: u32 = 0xf0;
const OFF_EOI: u32 = 0xb0;
const OFF_ICR_LOW: u32 = 0x300;
const OFF_ICR_HIGH: u32 = 0x310;
const OFF_LVT_TIMER: u32 = 0x320;
const OFF_INITIAL_COUNT: u32 = 0x380;
const OFF_CURRENT_COUNT: u32 = 0x390;
const OFF_DIVIDE: u32 = 0x3e0;
const ICR_DELIVERY_PENDING: u32 = 1 << 12;
const ICR_LEVEL_ASSERT: u32 = 1 << 14;
const X2APIC_ICR_MSR: u32 = 0x830;
const CALIBRATION_TICKS: u64 = 10;

pub const RESCHEDULE_VECTOR: u8 = 0x40;

enum Backend {
    XApic(VirtAddr),
    X2Apic,
}

static BACKEND: Once<Backend> = Once::new();
static TIMER_RELOAD: AtomicU64 = AtomicU64::new(0);

fn backend() -> &'static Backend {
    BACKEND.get().expect("lapic not initialized")
}

fn read_reg(offset: u32) -> u32 {
    match backend() {
        Backend::XApic(base) => unsafe {
            ((base.as_u64() + offset as u64) as *const u32).read_volatile()
        },
        Backend::X2Apic => unsafe { Msr::new(0x800 + (offset >> 4)).read() as u32 },
    }
}

fn write_reg(offset: u32, value: u32) {
    match backend() {
        Backend::XApic(base) => unsafe {
            ((base.as_u64() + offset as u64) as *mut u32).write_volatile(value)
        },
        Backend::X2Apic => unsafe { Msr::new(0x800 + (offset >> 4)).write(value as u64) },
    }
}

fn mode_name() -> &'static str {
    match backend() {
        Backend::XApic(_) => "xapic",
        Backend::X2Apic => "x2apic",
    }
}

pub fn init(mapper: &mut OffsetPageTable) {
    init_local(mapper);
    let version = read_reg(0x30) & 0xff;
    info!("lapic {} ready, version {:#x}", mode_name(), version);
}

pub fn init_local(mapper: &mut OffsetPageTable) {
    let base_msr = unsafe { Msr::new(APIC_BASE_MSR).read() };
    if base_msr & X2APIC_MODE != 0 {
        BACKEND.call_once(|| Backend::X2Apic);
    } else {
        let phys = PhysAddr::new(base_msr & 0xffff_f000);
        let page = Page::containing_address(VirtAddr::new(LAPIC_VIRT));
        if mapper.translate_addr(page.start_address()).is_none() {
            let frame =
                PhysFrame::<Size4KiB>::from_start_address(phys).expect("lapic frame address");
            let flags = PageTableFlags::PRESENT
                | PageTableFlags::WRITABLE
                | PageTableFlags::NO_EXECUTE
                | PageTableFlags::NO_CACHE;
            unsafe {
                mapper
                    .map_to(page, frame, flags, &mut Adapter)
                    .expect("lapic map")
                    .flush();
            }
        }
        BACKEND.call_once(|| Backend::XApic(VirtAddr::new(LAPIC_VIRT)));
    }
    if base_msr & BASE_ENABLE == 0 {
        unsafe { Msr::new(APIC_BASE_MSR).write(base_msr | BASE_ENABLE) };
    }
    write_reg(OFF_SVR, 0xff | SVR_ENABLE);
}

pub fn self_lapic_id() -> u32 {
    match backend() {
        Backend::XApic(_) => read_reg(0x20) >> 24,
        Backend::X2Apic => read_reg(0x20),
    }
}

pub fn calibrate() {
    write_reg(OFF_DIVIDE, DIVIDE_BY_16);
    write_reg(OFF_LVT_TIMER, TIMER_VECTOR as u32 | LVT_MASK);
    write_reg(OFF_INITIAL_COUNT, 0xffff_ffff);
    let start = ticks();
    let tsc_start = crate::arch::time::rdtsc();
    interrupts::enable();
    while ticks() - start < CALIBRATION_TICKS {
        spin_loop();
    }
    interrupts::disable();
    let tsc_end = crate::arch::time::rdtsc();
    let elapsed = 0xffff_ffffu64 - read_reg(OFF_CURRENT_COUNT) as u64;
    write_reg(OFF_INITIAL_COUNT, 0);
    let reload = elapsed / CALIBRATION_TICKS;
    TIMER_RELOAD.store(reload, Ordering::Relaxed);
    let tsc_hz = (tsc_end - tsc_start) * TICK_HZ / CALIBRATION_TICKS;
    crate::arch::time::set_tsc_hz(tsc_hz);
    info!(
        "lapic timer calibrated, {} ticks per {} ms, ~{} kHz, tsc {} Hz",
        reload,
        1000 / TICK_HZ,
        reload * TICK_HZ / 1000,
        tsc_hz
    );
}

pub fn start_timer() {
    write_reg(OFF_DIVIDE, DIVIDE_BY_16);
    write_reg(OFF_LVT_TIMER, TIMER_VECTOR as u32 | LVT_PERIODIC);
    write_reg(
        OFF_INITIAL_COUNT,
        TIMER_RELOAD.load(Ordering::Relaxed) as u32,
    );
}

pub fn end_of_interrupt() {
    write_reg(OFF_EOI, 0);
}

pub fn send_ipi(dest_lapic_id: u32, vector: u8) {
    match backend() {
        Backend::XApic(_) => {
            while read_reg(OFF_ICR_LOW) & ICR_DELIVERY_PENDING != 0 {
                spin_loop();
            }
            write_reg(OFF_ICR_HIGH, dest_lapic_id << 24);
            write_reg(OFF_ICR_LOW, vector as u32 | ICR_LEVEL_ASSERT);
        }
        Backend::X2Apic => {
            while read_reg(OFF_ICR_LOW) & ICR_DELIVERY_PENDING != 0 {
                spin_loop();
            }
            let command = ((dest_lapic_id as u64) << 32) | vector as u64;
            unsafe { Msr::new(X2APIC_ICR_MSR).write(command) };
        }
    }
}
