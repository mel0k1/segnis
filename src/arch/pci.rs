use core::cell::UnsafeCell;

use acpi::AcpiTables;
use acpi::mcfg::PciConfigRegions;
use log::info;
use virtio_drivers::device::blk::VirtIOBlk;
use virtio_drivers::transport::pci::bus::{
    BarInfo, Cam, Command, DeviceFunction, MemoryBarType, MmioCam, PciRoot,
};
use virtio_drivers::transport::pci::{PciTransport, VIRTIO_VENDOR_ID};

use crate::arch::hal::SegnisHal;
use crate::arch::madt;

type Blk = VirtIOBlk<SegnisHal, PciTransport>;

struct BlkCell(UnsafeCell<Option<Blk>>);

unsafe impl Sync for BlkCell {}

static BLK: BlkCell = BlkCell(UnsafeCell::new(None));

pub fn init(rsdp_address: usize) -> bool {
    let Some(ecam) = ecam_base(rsdp_address) else {
        return false;
    };
    crate::arch::mmio::map_ecam(ecam);
    let cam: MmioCam<'static> =
        unsafe { MmioCam::new(crate::arch::mmio::ECAM_VIRT as *mut u8, Cam::Ecam) };
    let mut root = PciRoot::new(cam);
    for (function, info) in root.enumerate_bus(0) {
        if info.vendor_id != VIRTIO_VENDOR_ID {
            continue;
        }
        let Some(device_type) = virtio_drivers::transport::pci::virtio_device_type(&info) else {
            continue;
        };
        if device_type != virtio_drivers::transport::DeviceType::Block {
            continue;
        }
        if !setup_bars(&mut root, function) {
            return false;
        }
        let transport =
            match unsafe { PciTransport::new::<SegnisHal, MmioCam>(&mut root, function) } {
                Ok(transport) => transport,
                Err(err) => {
                    log::error!("pci: transport failed: {err:?}");
                    return false;
                }
            };
        let blk = match VirtIOBlk::<SegnisHal, PciTransport>::new(transport) {
            Ok(blk) => blk,
            Err(err) => {
                log::error!("pci: blk init failed: {err:?}");
                return false;
            }
        };
        unsafe { *BLK.0.get() = Some(blk) };
        info!("pci: virtio block device {} ready", function);
        return true;
    }
    false
}

fn ecam_base(rsdp_address: usize) -> Option<u64> {
    if rsdp_address == 0 {
        return None;
    }
    let mut mapper = crate::mem::paging::init(crate::mem::paging::hhdm_offset());
    let handler = madt::mapper(&mut mapper);
    let tables = unsafe { AcpiTables::from_rsdp(handler, rsdp_address) };
    let tables = tables.ok()?;
    let regions = PciConfigRegions::new(&tables).ok()?;
    regions.physical_address(0, 0, 0, 0)
}

fn setup_bars(root: &mut PciRoot<MmioCam<'static>>, function: DeviceFunction) -> bool {
    let mut hole = 0xD000_0000u64;
    let mut bar_index = 0u8;
    while bar_index < 6 {
        let bar = match root.bar_info(function, bar_index) {
            Ok(bar) => bar,
            Err(_) => return false,
        };
        match bar {
            Some(BarInfo::Memory {
                address_type,
                address,
                size,
                ..
            }) => {
                if address == 0 {
                    let aligned = (hole + size - 1) & !(size - 1);
                    match address_type {
                        MemoryBarType::Width64 => root.set_bar_64(function, bar_index, aligned),
                        _ => root.set_bar_32(function, bar_index, aligned as u32),
                    }
                    hole = aligned + size;
                }
                bar_index += if address_type == MemoryBarType::Width64 {
                    2
                } else {
                    1
                };
            }
            Some(_) => bar_index += 1,
            None => bar_index += 1,
        }
    }
    root.set_command(
        function,
        Command::IO_SPACE | Command::MEMORY_SPACE | Command::BUS_MASTER,
    );
    true
}

pub fn read_sector(lba: u64, buf: &mut [u8]) -> bool {
    unsafe {
        let slot = &mut *BLK.0.get();
        let Some(blk) = slot.as_mut() else {
            return false;
        };
        match blk.read_blocks(lba as usize, buf) {
            Ok(()) => true,
            Err(err) => {
                log::error!("blk read {} failed: {:?}", lba, err);
                false
            }
        }
    }
}
