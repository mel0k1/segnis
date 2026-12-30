use core::ptr::NonNull;

use virtio_drivers::{BufferDirection, Hal};
use x86_64::VirtAddr;
use x86_64::structures::paging::Translate;

use crate::mem::{frame, paging};

pub struct SegnisHal;

unsafe impl Hal for SegnisHal {
    fn dma_alloc(
        pages: usize,
        _direction: BufferDirection,
        _access_platform: bool,
    ) -> (u64, NonNull<u8>) {
        let base = frame::alloc_contig(pages).expect("dma frames");
        let virt = paging::phys_to_virt(base);
        unsafe { core::ptr::write_bytes(virt.as_u64() as *mut u8, 0, pages * 4096) };
        let ptr = NonNull::new(virt.as_u64() as *mut u8).expect("dma virt");
        (base.as_u64(), ptr)
    }

    unsafe fn dma_dealloc(
        _paddr: u64,
        _vaddr: NonNull<u8>,
        _pages: usize,
        _access_platform: bool,
    ) -> i32 {
        0
    }

    unsafe fn mmio_phys_to_virt(paddr: u64, size: usize) -> NonNull<u8> {
        let virt = crate::arch::mmio::map_window(paddr, size);
        NonNull::new(virt as *mut u8).expect("mmio virt")
    }

    unsafe fn share(
        buffer: NonNull<[u8]>,
        _direction: BufferDirection,
        _access_platform: bool,
    ) -> u64 {
        let virt = VirtAddr::new(buffer.as_ptr() as *const u8 as u64);
        let mapper = paging::init(paging::hhdm_offset());
        mapper
            .translate_addr(virt)
            .expect("dma share translate")
            .as_u64()
    }

    unsafe fn unshare(
        _paddr: u64,
        _buffer: NonNull<[u8]>,
        _direction: BufferDirection,
        _access_platform: bool,
    ) {
    }
}
