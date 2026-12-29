use acpi::{AcpiHandler, AcpiTables, InterruptModel, PhysicalMapping};
use limine::request::RsdpRequest;
use log::{error, info};

use crate::mem::paging;

#[used]
#[unsafe(link_section = ".requests")]
static RSDP_REQUEST: RsdpRequest = RsdpRequest::new();

#[derive(Clone)]
struct HhdmHandler(u64);

impl AcpiHandler for HhdmHandler {
    unsafe fn map_physical_region<T>(
        &self,
        physical_address: usize,
        size: usize,
    ) -> PhysicalMapping<Self, T> {
        let virtual_address = (physical_address as u64 + self.0) as *mut T;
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

pub fn parse(rsdp_address: usize, physical: bool) {
    let offset = if physical { paging::hhdm_offset() } else { 0 };
    let tables = unsafe { AcpiTables::from_rsdp(HhdmHandler(offset), rsdp_address) };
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
