use alloc::string::String;
use goblin::elf::Elf;
use goblin::elf::program_header::{PF_R, PF_W, PF_X, PT_INTERP, PT_LOAD};
use log::info;
use x86_64::VirtAddr;
use x86_64::structures::paging::{Mapper, Page, PageTableFlags, Size4KiB};

use crate::mem::frame::{self, Adapter};
use crate::mem::paging;
use crate::process;

pub const USER_STACK_TOP: u64 = 0x0000_7000_0000_0000;
pub const INTERP_BASE_MIN: u64 = 0x5500_0000;

pub struct ExecInfo {
    pub base: u64,
    pub entry: u64,
    pub phdr: u64,
    pub phnum: u64,
    pub interp: Option<String>,
}

pub fn load(image: &[u8], process_handle: usize) -> Option<ExecInfo> {
    let elf = Elf::parse(image).ok()?;
    let base = if elf.header.e_type == goblin::elf::header::ET_DYN {
        0x400000 + (crate::arch::time::rand_u64() % 32) * 0x200000
    } else {
        0
    };
    let interp = elf
        .program_headers
        .iter()
        .find(|ph| ph.p_type == PT_INTERP)
        .and_then(|ph| {
            let start = ph.p_offset as usize;
            let end = start + ph.p_filesz as usize;
            if end <= image.len() {
                let bytes = &image[start..end];
                let len = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
                core::str::from_utf8(&bytes[..len])
                    .ok()
                    .map(alloc::string::String::from)
            } else {
                None
            }
        });
    load_elf(image, process_handle, base, interp, true)
}

pub fn load_interp(image: &[u8], process_handle: usize) -> Option<ExecInfo> {
    let base = INTERP_BASE_MIN + (crate::arch::time::rand_u64() % 32) * 0x100000;
    load_elf(image, process_handle, base, None, false)
}

fn load_elf(
    image: &[u8],
    process_handle: usize,
    base: u64,
    interp: Option<String>,
    map_stack: bool,
) -> Option<ExecInfo> {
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
        let vstart = (base + ph.p_vaddr) & !0xfff;
        let vend = (base + ph.p_vaddr + ph.p_memsz + 0xfff) & !0xfff;
        let prot = ((ph.p_flags & PF_R != 0) as u8)
            | (((ph.p_flags & PF_W != 0) as u8) << 1)
            | (((ph.p_flags & PF_X != 0) as u8) << 2);
        process::add_vma(process_handle, vstart, vend, prot);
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
            fill_page(image, ph, page, frame, base);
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
    const STACK_PAGES: u64 = 64;
    if map_stack {
        let stack_flags = PageTableFlags::PRESENT
            | PageTableFlags::WRITABLE
            | PageTableFlags::USER_ACCESSIBLE
            | PageTableFlags::NO_EXECUTE;
        process::add_vma(
            process_handle,
            USER_STACK_TOP - STACK_PAGES * 0x1000,
            USER_STACK_TOP,
            3,
        );
        let mut stack_cursor = USER_STACK_TOP - STACK_PAGES * 0x1000;
        while stack_cursor < USER_STACK_TOP {
            let frame = frame::alloc()?;
            let stack_page = Page::<Size4KiB>::containing_address(VirtAddr::new(stack_cursor));
            unsafe {
                mapper
                    .map_to(stack_page, frame, stack_flags, &mut Adapter)
                    .expect("user stack map")
                    .flush();
                let stack_virt = paging::phys_to_virt(frame.start_address());
                core::ptr::write_bytes(stack_virt.as_u64() as *mut u8, 0, 0x1000);
            }
            stack_cursor += 0x1000;
        }
    }
    let mut phdr = 0u64;
    for ph in elf.program_headers.iter() {
        if ph.p_type != PT_LOAD {
            continue;
        }
        if ph.p_offset <= elf.header.e_phoff && elf.header.e_phoff < ph.p_offset + ph.p_filesz {
            phdr = base + ph.p_vaddr + (elf.header.e_phoff - ph.p_offset);
            break;
        }
    }
    Some(ExecInfo {
        base,
        entry: base + elf.entry,
        phdr,
        phnum: elf.header.e_phnum as u64,
        interp,
    })
}

fn fill_page(
    image: &[u8],
    ph: &goblin::elf::program_header::ProgramHeader,
    page: u64,
    frame: x86_64::structures::paging::PhysFrame<Size4KiB>,
    base: u64,
) {
    unsafe {
        let virt = paging::phys_to_virt(frame.start_address()).as_u64() as *mut u8;
        core::ptr::write_bytes(virt, 0, 0x1000);
        let virt_lo = base + ph.p_vaddr;
        let virt_hi = base + ph.p_vaddr + ph.p_filesz;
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
