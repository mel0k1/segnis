use goblin::elf::Elf;
use goblin::elf::program_header::{PF_W, PF_X, PT_LOAD};
use log::info;
use x86_64::VirtAddr;
use x86_64::structures::paging::{Mapper, Page, PageTableFlags, Size4KiB};

use crate::mem::frame::{self, Adapter};
use crate::mem::paging;
use crate::process;

pub const USER_STACK_TOP: u64 = 0x0000_7000_0000_0000;

pub fn load(image: &'static [u8], process_handle: usize) -> Option<(u64, u64)> {
    let space = process::space_of(process_handle);
    let mut mapper = space.mapper().expect("process mapper");
    let elf = Elf::parse(image).ok()?;
    info!(
        "elf: entry {:#x}, {} load segments",
        elf.entry,
        elf.program_headers
            .iter()
            .filter(|ph| ph.p_type == PT_LOAD)
            .count()
    );
    for ph in elf.program_headers.iter() {
        if ph.p_type != PT_LOAD || ph.p_memsz == 0 {
            continue;
        }
        let mut flags =
            PageTableFlags::PRESENT | PageTableFlags::USER_ACCESSIBLE | PageTableFlags::NO_EXECUTE;
        if ph.p_flags & PF_W != 0 {
            flags |= PageTableFlags::WRITABLE;
        }
        if ph.p_flags & PF_X != 0 {
            flags.remove(PageTableFlags::NO_EXECUTE);
        }
        let copy_flags = flags | PageTableFlags::WRITABLE;
        let vstart = ph.p_vaddr & !0xfff;
        let vend = (ph.p_vaddr + ph.p_memsz + 0xfff) & !0xfff;
        let mut page = vstart;
        while page < vend {
            let frame = frame::alloc()?;
            let page_handle = Page::<Size4KiB>::containing_address(VirtAddr::new(page));
            unsafe {
                mapper
                    .map_to(page_handle, frame, copy_flags, &mut Adapter)
                    .expect("user map")
                    .flush();
            }
            fill_page(image, ph, page, frame);
            page += 0x1000;
        }
        if !flags.contains(PageTableFlags::WRITABLE) {
            for page in (vstart..vend).step_by(0x1000) {
                let page_handle = Page::<Size4KiB>::containing_address(VirtAddr::new(page));
                unsafe {
                    mapper
                        .update_flags(page_handle, flags)
                        .expect("user protect")
                        .flush();
                }
            }
        }
    }
    let frame = frame::alloc()?;
    let stack_flags = PageTableFlags::PRESENT
        | PageTableFlags::WRITABLE
        | PageTableFlags::USER_ACCESSIBLE
        | PageTableFlags::NO_EXECUTE;
    let stack_page = Page::<Size4KiB>::containing_address(VirtAddr::new(USER_STACK_TOP - 0x1000));
    unsafe {
        mapper
            .map_to(stack_page, frame, stack_flags, &mut Adapter)
            .expect("user stack map")
            .flush();
        let stack_virt = paging::phys_to_virt(frame.start_address());
        core::ptr::write_bytes(stack_virt.as_u64() as *mut u8, 0, 0x1000);
    }
    Some((elf.entry, USER_STACK_TOP))
}

fn fill_page(
    image: &[u8],
    ph: &goblin::elf::program_header::ProgramHeader,
    page: u64,
    frame: x86_64::structures::paging::PhysFrame<Size4KiB>,
) {
    unsafe {
        let virt = paging::phys_to_virt(frame.start_address()).as_u64() as *mut u8;
        core::ptr::write_bytes(virt, 0, 0x1000);
        let virt_lo = ph.p_vaddr;
        let virt_hi = ph.p_vaddr + ph.p_filesz;
        let lo = page.max(virt_lo);
        let hi = (page + 0x1000).min(virt_hi);
        if lo < hi {
            let src = (ph.p_offset + (lo - virt_lo)) as usize;
            if src + (hi - lo) as usize <= image.len() {
                core::ptr::copy_nonoverlapping(
                    image.as_ptr().add(src),
                    virt.add((lo - page) as usize),
                    (hi - lo) as usize,
                );
            }
        }
    }
}
