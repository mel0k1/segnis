use goblin::elf::Elf;
use goblin::elf::program_header::{PF_W, PF_X, PT_LOAD};
use x86_64::VirtAddr;
use x86_64::structures::paging::{Page, PageTableFlags, Size4KiB};

use crate::mem::frame::{self, Adapter};
use crate::mem::paging;
use crate::process;
use x86_64::structures::paging::{Mapper, Translate};

pub const VDSO_BASE: u64 = 0x7ff0_0000_0000;
const VVAR_OFFSET: u64 = 0x8000;

static VDSO_IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vdso.so"));

#[repr(C)]
pub struct Vvar {
    pub seq: u32,
    pub mult: u32,
    pub shift: u32,
    pub base_sec: i64,
    pub base_nsec: u64,
    pub base_tsc: u64,
    pub calls: u32,
    pub pad: [u32; 3],
}

pub fn map_vdso(process_handle: usize) -> Option<u64> {
    let space = process::space_of(process_handle);
    let mut mapper = space.mapper().expect("vdso mapper");
    let elf = Elf::parse(VDSO_IMAGE).ok()?;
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
        let vstart = (VDSO_BASE + ph.p_vaddr) & !0xfff;
        let vend = (VDSO_BASE + ph.p_vaddr + ph.p_memsz + 0xfff) & !0xfff;
        let mut page = vstart;
        while page < vend {
            let frame = frame::alloc()?;
            let page_handle = Page::<Size4KiB>::containing_address(VirtAddr::new(page));
            unsafe {
                mapper
                    .map_to(page_handle, frame, copy_flags, &mut Adapter)
                    .expect("vdso map")
                    .flush();
            }
            fill_vdso_page(ph, page, frame);
            if !flags.contains(PageTableFlags::WRITABLE) {
                let page_handle = Page::<Size4KiB>::containing_address(VirtAddr::new(page));
                unsafe {
                    mapper
                        .update_flags(page_handle, flags)
                        .expect("vdso protect")
                        .flush();
                }
            }
            page += 0x1000;
        }
    }
    let vvar_addr = VDSO_BASE + VVAR_OFFSET;
    let frame = frame::alloc()?;
    let page = Page::<Size4KiB>::containing_address(VirtAddr::new(vvar_addr));
    unsafe {
        mapper
            .map_to(
                page,
                frame,
                PageTableFlags::PRESENT
                    | PageTableFlags::WRITABLE
                    | PageTableFlags::USER_ACCESSIBLE,
                &mut Adapter,
            )
            .expect("vvar map")
            .flush();
    }
    let vvar = init_vvar(frame);
    process::add_vma(process_handle, VDSO_BASE, VDSO_BASE + 0x9000, 5);
    let _ = vvar;
    Some(VDSO_BASE)
}

fn init_vvar(frame: x86_64::structures::paging::PhysFrame<Size4KiB>) -> &'static mut Vvar {
    let virt = paging::phys_to_virt(frame.start_address());
    let vvar = unsafe { &mut *(virt.as_u64() as *mut Vvar) };
    unsafe { core::ptr::write_bytes(virt.as_u64() as *mut u8, 0, 0x1000) };
    let tsc_hz = crate::arch::time::tsc_hz().max(1);
    let shift = 10u32;
    let mult = (((1u64 << shift) * 1_000_000_000u64) / tsc_hz) as u32;
    log::info!("vdso init tsc {} mult {}", tsc_hz, mult);
    let realtime = crate::arch::time::realtime_ns();
    vvar.mult = mult;
    vvar.shift = shift;
    vvar.base_sec = (realtime / 1_000_000_000u128) as i64;
    vvar.base_nsec = (realtime % 1_000_000_000u128) as u64;
    vvar.base_tsc = crate::arch::time::rdtsc();
    vvar.calls = 0;
    vvar.seq = 0;
    vvar
}

fn fill_vdso_page(
    ph: &goblin::elf::program_header::ProgramHeader,
    page: u64,
    frame: x86_64::structures::paging::PhysFrame<Size4KiB>,
) {
    unsafe {
        let virt = paging::phys_to_virt(frame.start_address()).as_u64() as *mut u8;
        core::ptr::write_bytes(virt, 0, 0x1000);
        let virt_lo = ph.p_vaddr;
        let virt_hi = ph.p_vaddr + ph.p_filesz;
        let page_lo = page - VDSO_BASE;
        let lo = page_lo.max(virt_lo);
        let hi = (page_lo + 0x1000).min(virt_hi);
        if lo < hi {
            let src = (ph.p_offset + (lo - virt_lo)) as usize;
            if src + (hi - lo) as usize <= VDSO_IMAGE.len() {
                core::ptr::copy_nonoverlapping(
                    VDSO_IMAGE.as_ptr().add(src),
                    virt.add((lo - page_lo) as usize),
                    (hi - lo) as usize,
                );
            }
        }
    }
}

pub fn vdso_ready(process_handle: usize) -> bool {
    let vvar_addr = VDSO_BASE + VVAR_OFFSET;
    let space = process::space_of(process_handle);
    let Some(mapper) = space.mapper() else {
        return false;
    };
    let Some(physical) = mapper.translate_addr(VirtAddr::new(vvar_addr)) else {
        return false;
    };
    let virt = paging::phys_to_virt(physical);
    let vvar = unsafe { &*(virt.as_u64() as *const Vvar) };
    vvar.seq == 0 && vvar.mult != 0
}

pub fn vdso_calls(process_handle: usize) -> u32 {
    let vvar_addr = VDSO_BASE + VVAR_OFFSET;
    let space = process::space_of(process_handle);
    let Some(mapper) = space.mapper() else {
        return 0;
    };
    let Some(physical) = mapper.translate_addr(VirtAddr::new(vvar_addr)) else {
        return 0;
    };
    let virt = paging::phys_to_virt(physical);
    unsafe { (*(virt.as_u64() as *const Vvar)).calls }
}
