use core::sync::atomic::{AtomicU64, Ordering};

use x86_64::registers::control::{Cr3, Cr3Flags};
use x86_64::structures::paging::page_table::PageTableEntry;
use x86_64::structures::paging::{
    Mapper, OffsetPageTable, Page, PageTable, PageTableFlags, PhysFrame, Size4KiB,
};
use x86_64::{PhysAddr, VirtAddr};

use crate::mem::{frame, paging};

static BOOT_PML4: AtomicU64 = AtomicU64::new(0);

pub fn note_boot() {
    let (frame, _) = Cr3::read();
    BOOT_PML4.store(frame.start_address().as_u64(), Ordering::Relaxed);
}

fn boot_frame() -> PhysFrame<Size4KiB> {
    PhysFrame::from_start_address(PhysAddr::new(BOOT_PML4.load(Ordering::Relaxed)))
        .expect("boot pml4")
}

pub struct AddressSpace {
    pml4: Option<PhysFrame<Size4KiB>>,
}

impl AddressSpace {
    pub const fn empty() -> Self {
        Self { pml4: None }
    }

    pub fn new_kernel_clone() -> Self {
        let frame = frame::alloc().expect("no frames for address space");
        let boot = boot_frame();
        let hhdm = paging::hhdm_offset();
        let src = (hhdm + boot.start_address().as_u64()) as *const PageTable;
        let dst = (hhdm + frame.start_address().as_u64()) as *mut PageTable;
        unsafe {
            let source = &*src;
            let destination = &mut *dst;
            for index in 0..512 {
                destination[index] = if index >= 256 {
                    source[index].clone()
                } else {
                    PageTableEntry::new()
                };
            }
        }
        Self { pml4: Some(frame) }
    }

    pub fn activate(&self) {
        let target = match self.pml4 {
            Some(frame) => frame,
            None => boot_frame(),
        };
        unsafe { Cr3::write(target, Cr3Flags::empty()) };
    }

    pub fn pml4_frame(&self) -> Option<PhysFrame<Size4KiB>> {
        self.pml4
    }

    pub fn mapper(&self) -> Option<OffsetPageTable<'static>> {
        let frame = self.pml4?;
        let virt = paging::phys_to_virt(frame.start_address());
        Some(unsafe {
            OffsetPageTable::new(
                &mut *(virt.as_u64() as *mut PageTable),
                VirtAddr::new(paging::hhdm_offset()),
            )
        })
    }

    pub fn map_user_page(&self, virt: VirtAddr, frame: PhysFrame<Size4KiB>, flags: PageTableFlags) {
        let mut mapper = self.mapper().expect("no address space");
        let page = Page::<Size4KiB>::containing_address(virt);
        unsafe {
            mapper
                .map_to(page, frame, flags, &mut frame::Adapter)
                .expect("user map")
                .flush();
        }
    }
}
