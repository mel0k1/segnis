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
            match mapper.map_to(page, frame, flags, &mut frame::Adapter) {
                Ok(flush) => {
                    flush.flush();
                    crate::process::relax_parent_flags(virt.as_u64(), flags);
                }
                Err(x86_64::structures::paging::mapper::MapToError::PageAlreadyMapped(
                    existing,
                )) => {
                    log::warn!(
                        "map_user_page skip {:#x} already {:#x} walk {}",
                        virt,
                        existing.start_address().as_u64(),
                        describe_pte(virt.as_u64())
                    );
                    crate::process::relax_parent_flags(virt.as_u64(), flags);
                }
                Err(error) => panic!("user map {error:?} at {virt:?}"),
            }
        }
    }
}

pub fn describe_pte(virt: u64) -> alloc::string::String {
    let pml4_index = (virt >> 39) & 0x1ff;
    let pdpt_index = (virt >> 30) & 0x1ff;
    let pd_index = (virt >> 21) & 0x1ff;
    let pt_index = (virt >> 12) & 0x1ff;
    let hhdm = crate::mem::paging::hhdm_offset();
    unsafe {
        let cr3 = x86_64::registers::control::Cr3::read()
            .0
            .start_address()
            .as_u64();
        let pml4_table = (hhdm + cr3) as *const u64;
        let pml4_entry = *pml4_table.add(pml4_index as usize);
        if pml4_entry & 1 == 0 {
            return alloc::format!("pml4 not present for {:#x}", virt);
        }
        let pdpt_table = (hhdm + (pml4_entry & 0x000f_ffff_ffff_f000)) as *const u64;
        let pdpt_entry = *pdpt_table.add(pdpt_index as usize);
        if pdpt_entry & 1 == 0 {
            return alloc::format!("pdpt not present for {:#x}", virt);
        }
        let pd_table = (hhdm + (pdpt_entry & 0x000f_ffff_ffff_f000)) as *const u64;
        let pd_entry = *pd_table.add(pd_index as usize);
        if pd_entry & 1 == 0 {
            return alloc::format!("pd not present for {:#x}", virt);
        }
        if pd_entry & 0x80 != 0 {
            return alloc::format!("1G page for {:#x} flags {:#x}", virt, pd_entry & 0xfff);
        }
        let pt_table = (hhdm + (pd_entry & 0x000f_ffff_ffff_f000)) as *const u64;
        let pt_entry = *pt_table.add(pt_index as usize);
        alloc::format!(
            "pte for {:#x}: {:#x} (present {} writable {} user {} nx {})",
            virt,
            pt_entry,
            pt_entry & 1 != 0,
            pt_entry & 2 != 0,
            pt_entry & 4 != 0,
            pt_entry & 0x8000_0000_0000_0000 != 0
        )
    }
}
