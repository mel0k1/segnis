use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use acpi::AcpiTables;
use acpi::mcfg::PciConfigRegions;
use log::info;
use virtio_drivers::device::blk::VirtIOBlk;
use virtio_drivers::transport::DeviceType;
use virtio_drivers::transport::pci::bus::{
    BarInfo, Cam, Command, DeviceFunction, MemoryBarType, MmioCam, PciRoot,
};
use virtio_drivers::transport::pci::{PciTransport, VIRTIO_VENDOR_ID};

use crate::arch::hal::SegnisHal;
use crate::arch::madt;

type Blk = VirtIOBlk<SegnisHal, PciTransport>;

struct BlkCell(UnsafeCell<[Option<Blk>; 2]>);

unsafe impl Sync for BlkCell {}

static BLK: BlkCell = BlkCell(UnsafeCell::new([None, None]));
static RSDP: AtomicUsize = AtomicUsize::new(0);
static ECAM: AtomicU64 = AtomicU64::new(0);

pub fn init(rsdp_address: usize) -> bool {
    RSDP.store(rsdp_address, Ordering::Relaxed);
    let disks = scan_all(DeviceType::Block);
    if disks.is_empty() {
        return false;
    }
    let count = disks.len().min(2);
    for (index, transport) in disks.into_iter().take(count).enumerate() {
        match VirtIOBlk::<SegnisHal, PciTransport>::new(transport) {
            Ok(blk) => {
                unsafe { (*BLK.0.get())[index] = Some(blk) };
                info!("pci: virtio block disk {} ready", index);
            }
            Err(err) => {
                log::error!("pci: disk {} init failed: {err:?}", index);
            }
        }
    }
    unsafe { (*BLK.0.get())[0].is_some() }
}

pub fn scan_all(kind: DeviceType) -> alloc::vec::Vec<PciTransport> {
    let mut found = alloc::vec::Vec::new();
    let Some(_ecam) = ecam_base() else {
        return found;
    };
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
        if device_type != kind {
            continue;
        }
        if !setup_bars(&mut root, function) {
            continue;
        }
        let transport =
            match unsafe { PciTransport::new::<SegnisHal, MmioCam>(&mut root, function) } {
                Ok(transport) => transport,
                Err(err) => {
                    log::error!("pci: transport failed: {err:?}");
                    continue;
                }
            };
        info!("pci: virtio device {:?} {} ready", kind, function);
        found.push(transport);
    }
    found
}

fn ecam_base() -> Option<u64> {
    if let Some(ecam) = ECAM.load(Ordering::Relaxed).checked_sub(1) {
        return Some(ecam);
    }
    let rsdp_address = RSDP.load(Ordering::Relaxed);
    if rsdp_address == 0 {
        return None;
    }
    let mut mapper = crate::mem::paging::init(crate::mem::paging::hhdm_offset());
    let handler = madt::mapper(&mut mapper);
    let tables = unsafe { AcpiTables::from_rsdp(handler, rsdp_address) };
    let tables = tables.ok()?;
    let regions = PciConfigRegions::new(&tables).ok()?;
    let ecam = regions.physical_address(0, 0, 0, 0)?;
    crate::arch::mmio::map_ecam(ecam);
    ECAM.store(ecam + 1, Ordering::Relaxed);
    Some(ecam)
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

pub fn disk_count() -> usize {
    unsafe { (*BLK.0.get()).iter().filter(|slot| slot.is_some()).count() }
}

pub fn write_sector(disk: usize, lba: u64, buf: &[u8]) -> bool {
    let mut attempt = 0;
    loop {
        if raw_write_sector(disk, lba, buf) {
            let mut back = [0u8; 512];
            if read_sector(disk, lba, &mut back) && &back[..] == buf {
                return true;
            }
        }
        attempt += 1;
        if attempt >= 3 {
            return false;
        }
    }
}

fn raw_write_sector(disk: usize, lba: u64, buf: &[u8]) -> bool {
    unsafe {
        let slot = &mut (*BLK.0.get())[disk];
        let Some(blk) = slot.as_mut() else {
            return false;
        };
        match blk.write_blocks(lba as usize, buf) {
            Ok(()) => true,
            Err(err) => {
                log::error!("blk write {} failed: {:?}", lba, err);
                false
            }
        }
    }
}

pub fn read_sector(disk: usize, lba: u64, buf: &mut [u8]) -> bool {
    unsafe {
        let slot = &mut (*BLK.0.get())[disk];
        let Some(blk) = slot.as_mut() else {
            return false;
        };
        let result = match blk.read_blocks(lba as usize, buf) {
            Ok(()) => true,
            Err(err) => {
                log::error!("blk read disk {} lba {} failed: {:?}", disk, lba, err);
                false
            }
        };
        if disk == 1 && (2660..=2664).contains(&lba) {
            log::debug!(
                "probe read disk {} lba {} ok {} first {:#x}",
                disk,
                lba,
                result,
                buf[0]
            );
        }
        result
    }
}
