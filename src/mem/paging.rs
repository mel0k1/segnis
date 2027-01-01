use core::sync::atomic::{AtomicU64, Ordering};

use x86_64::registers::control::Cr3;
use x86_64::structures::paging::{OffsetPageTable, PageTable, Translate};
use x86_64::{PhysAddr, VirtAddr};

static HHDM: AtomicU64 = AtomicU64::new(0);

pub fn hhdm_offset() -> u64 {
    HHDM.load(Ordering::Relaxed)
}

pub fn init(offset: u64) -> OffsetPageTable<'static> {
    HHDM.store(offset, Ordering::Relaxed);
    let (frame, _) = Cr3::read();
    let table = unsafe { &mut *((offset + frame.start_address().as_u64()) as *mut PageTable) };
    unsafe { OffsetPageTable::new(table, VirtAddr::new(offset)) }
}

pub fn phys_to_virt(address: PhysAddr) -> VirtAddr {
    let virt = VirtAddr::new(HHDM.load(Ordering::Relaxed)).as_u64() + address.as_u64();
    VirtAddr::new_truncate(virt)
}

pub fn translate(mapper: &OffsetPageTable, address: VirtAddr) -> Option<PhysAddr> {
    mapper.translate_addr(address)
}
