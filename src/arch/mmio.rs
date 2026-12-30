use core::sync::atomic::{AtomicU64, Ordering};

use log::error;
use x86_64::PhysAddr;
use x86_64::VirtAddr;
use x86_64::structures::paging::{Mapper, Page, PageTableFlags, PhysFrame, Size2MiB, Size4KiB};

use crate::mem::{frame, paging};

pub const ECAM_VIRT: u64 = 0xffff_c200_0000_0000;
const REGION_BASE: u64 = 0xffff_c300_0000_0000;
const REGION_LIMIT: u64 = 0xffff_c400_0000_0000;

static CURSOR: AtomicU64 = AtomicU64::new(REGION_BASE);

pub fn map_ecam(ecam: u64) {
    let aligned = ecam & !0x1F_FFFF;
    let mut mapper = paging::init(paging::hhdm_offset());
    let page = Page::<Size2MiB>::containing_address(VirtAddr::new(ECAM_VIRT));
    let frame = PhysFrame::<Size2MiB>::from_start_address(PhysAddr::new(aligned))
        .expect("ecam frame address");
    unsafe {
        mapper
            .map_to(page, frame, mmio_flags(), &mut frame::Adapter)
            .expect("ecam map")
            .flush();
    }
}

pub fn map_window(physical: u64, size: usize) -> u64 {
    let page_lo = physical & !0xfff;
    let page_hi = (physical + size.max(1) as u64 + 0xfff) & !0xfff;
    let count = ((page_hi - page_lo) / 0x1000).max(1);
    let virt_base = CURSOR.fetch_add(count * 0x1000, Ordering::Relaxed);
    if virt_base + count * 0x1000 > REGION_LIMIT {
        error!("mmio region exhausted");
        return 0;
    }
    let mut mapper = paging::init(paging::hhdm_offset());
    for index in 0..count {
        let page = Page::<Size4KiB>::containing_address(VirtAddr::new(virt_base + index * 0x1000));
        let frame =
            PhysFrame::<Size4KiB>::from_start_address(PhysAddr::new(page_lo + index * 0x1000))
                .expect("mmio frame address");
        unsafe {
            mapper
                .map_to(page, frame, mmio_flags(), &mut frame::Adapter)
                .expect("mmio map")
                .flush();
        }
    }
    virt_base + (physical - page_lo)
}

fn mmio_flags() -> PageTableFlags {
    PageTableFlags::PRESENT
        | PageTableFlags::WRITABLE
        | PageTableFlags::NO_CACHE
        | PageTableFlags::NO_EXECUTE
}
