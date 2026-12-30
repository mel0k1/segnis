use acpi::{AcpiHandler, AcpiTables, InterruptModel, PhysicalMapping};
use core::sync::atomic::{AtomicU64, Ordering};
use log::{error, info};
use x86_64::PhysAddr;
use x86_64::VirtAddr;
use x86_64::structures::paging::{
    Mapper, OffsetPageTable, Page, PageTableFlags, PhysFrame, Size4KiB,
};

use crate::mem::{frame, paging};

const REGION_BASE: u64 = 0xffff_c100_0000_0000;

static REGION_CURSOR: AtomicU64 = AtomicU64::new(REGION_BASE);

#[derive(Clone)]
enum Mode {
    Physical(*mut OffsetPageTable<'static>),
    Virtual,
}

#[derive(Clone)]
pub struct TableMapper(Mode);

impl TableMapper {
    unsafe fn map_range(&self, physical_address: usize, size: usize) -> u64 {
        let Mode::Physical(mapper_ptr) = self.0 else {
            return physical_address as u64;
        };
        let page_phys = (physical_address as u64) & !0xfff;
        let end_phys = (physical_address as u64 + size as u64 + 0xfff) & !0xfff;
        let count = (end_phys - page_phys) / 0x1000;
        let virt_base = REGION_CURSOR.fetch_add(count * 0x1000, Ordering::Relaxed);
        let mapper = unsafe { &mut *mapper_ptr };
        for i in 0..count {
            let frame_handle =
                PhysFrame::<Size4KiB>::from_start_address(PhysAddr::new(page_phys + i * 0x1000))
                    .expect("table frame address");
            let page = Page::containing_address(VirtAddr::new(virt_base + i * 0x1000));
            let flags =
                PageTableFlags::PRESENT | PageTableFlags::WRITABLE | PageTableFlags::NO_EXECUTE;
            unsafe {
                mapper
                    .map_to(page, frame_handle, flags, &mut frame::Adapter)
                    .expect("table map")
                    .flush();
            }
        }
        virt_base + (physical_address as u64 - page_phys)
    }
}

impl AcpiHandler for TableMapper {
    unsafe fn map_physical_region<T>(
        &self,
        physical_address: usize,
        size: usize,
    ) -> PhysicalMapping<Self, T> {
        let virtual_address = unsafe { self.map_range(physical_address, size) } as *mut T;
        unsafe {
            PhysicalMapping::new(
                physical_address,
                core::ptr::NonNull::new_unchecked(virtual_address),
                size,
                size,
                self.clone(),
            )
        }
    }

    fn unmap_physical_region<T>(_region: &PhysicalMapping<Self, T>) {}
}

pub fn mapper(offset_mapper: &mut OffsetPageTable<'static>) -> TableMapper {
    TableMapper(Mode::Physical(offset_mapper as *mut _))
}

pub fn parse(rsdp_address: usize, physical: bool) {
    if rsdp_address == 0 {
        error!("madt: no rsdp address");
        return;
    }
    let mut mapper = paging::init(paging::hhdm_offset());
    let mode = if physical {
        Mode::Physical(&mut mapper)
    } else {
        Mode::Virtual
    };
    let handler = TableMapper(mode);
    let tables = unsafe { AcpiTables::from_rsdp(handler, rsdp_address) };
    let tables = match tables {
        Ok(tables) => tables,
        Err(err) => {
            error!("madt: rsdp parse failed: {err:?}");
            return;
        }
    };
    let info = match tables.platform_info() {
        Ok(info) => info,
        Err(err) => {
            error!("madt: platform info failed: {err:?}");
            return;
        }
    };
    let Some(processors) = info.processor_info else {
        error!("madt: no processor info");
        return;
    };
    info!(
        "madt: bsp lapic {} uid {}",
        processors.boot_processor.local_apic_id, processors.boot_processor.processor_uid
    );
    for processor in processors.application_processors.iter() {
        info!(
            "madt: ap lapic {} uid {} state {:?}",
            processor.local_apic_id, processor.processor_uid, processor.state
        );
    }
    if let InterruptModel::Apic(apic) = info.interrupt_model {
        info!("madt: apic base {:#x}", apic.local_apic_address);
    }
}
