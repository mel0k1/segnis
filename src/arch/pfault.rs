use crate::mem::frame;
use crate::mem::paging;
use crate::task;
use x86_64::VirtAddr;
use x86_64::structures::paging::{Mapper, Page, PageTableFlags, Size4KiB};

core::arch::global_asm!(
    ".globl _pfault_entry",
    "_pfault_entry:",
    "push rcx",
    "push rax",
    "push rdx",
    "push rbx",
    "push rbp",
    "push rsi",
    "push rdi",
    "push r15",
    "push r14",
    "push r13",
    "push r12",
    "push r11",
    "push r10",
    "push r9",
    "push r8",
    "mov rdi, rsp",
    "lea rsi, [rsp + 120]",
    "call {handler}",
    "pop r8",
    "pop r9",
    "pop r10",
    "pop r11",
    "pop r12",
    "pop r13",
    "pop r14",
    "pop r15",
    "pop rdi",
    "pop rsi",
    "pop rbp",
    "pop rbx",
    "pop rdx",
    "pop rax",
    "pop rcx",
    "add rsp, 8",
    "iretq",
    handler = sym pfault_handler,
);

unsafe extern "C" {
    fn _pfault_entry();
}

pub fn pfault_entry() -> u64 {
    _pfault_entry as *const () as u64
}

const SIGSEGV: u64 = 11;
const STACK_SLACK: u64 = 0x10_0000;
const FRAME_SIZE: u64 = 440;

fn cow_copy(virt: u64) -> bool {
    let me = task::current_process();
    if !crate::process::vma_writable_at(me, virt) {
        return false;
    }
    let space = crate::process::space_of(me);
    let Some(mut mapper) = space.mapper() else {
        return false;
    };
    let page = Page::<Size4KiB>::containing_address(VirtAddr::new(virt));
    let Ok(old_frame) = mapper.translate_page(page) else {
        return false;
    };
    let Some(new_frame) = frame::alloc() else {
        return false;
    };
    let src = paging::phys_to_virt(old_frame.start_address()).as_u64() as *const u8;
    let dst = paging::phys_to_virt(new_frame.start_address()).as_u64() as *mut u8;
    unsafe { core::ptr::copy_nonoverlapping(src, dst, 0x1000) };
    unsafe {
        mapper.unmap(page).expect("cow unmap").1.flush();
        mapper
            .map_to(
                page,
                new_frame,
                writable_flags(),
                &mut crate::mem::frame::Adapter,
            )
            .expect("cow map")
            .flush();
    }
    crate::process::relax_parent_flags(virt, writable_flags());
    true
}

fn writable_flags() -> PageTableFlags {
    PageTableFlags::PRESENT | PageTableFlags::USER_ACCESSIBLE | PageTableFlags::WRITABLE
}

fn grow_stack(virt: u64) -> bool {
    let top = crate::user::USER_STACK_TOP;
    let floor = top - 64 * 0x1000;
    if virt >= floor || top - virt > STACK_SLACK + 64 * 0x1000 {
        return false;
    }
    let space = crate::process::space_of(task::current_process());
    let mut mapper = space.mapper().expect("stack growth mapper");
    let mut cursor = virt & !0xfff;
    while cursor < floor {
        let Some(new_frame) = frame::alloc() else {
            return false;
        };
        let page = Page::<Size4KiB>::containing_address(VirtAddr::new(cursor));
        unsafe {
            mapper
                .map_to(
                    page,
                    new_frame,
                    writable_flags() | PageTableFlags::NO_EXECUTE,
                    &mut crate::mem::frame::Adapter,
                )
                .expect("stack growth map")
                .flush();
            let zero = paging::phys_to_virt(new_frame.start_address());
            core::ptr::write_bytes(zero.as_u64() as *mut u8, 0, 0x1000);
        }
        crate::process::relax_parent_flags(cursor, writable_flags() | PageTableFlags::NO_EXECUTE);
        cursor += 0x1000;
    }
    true
}

fn pte_entry(virt: u64) -> Option<u64> {
    unsafe {
        let cr3 = x86_64::registers::control::Cr3::read()
            .0
            .start_address()
            .as_u64();
        let hhdm = paging::hhdm_offset();
        let pml4_entry = *((hhdm + cr3) as *const u64).add(((virt >> 39) & 0x1ff) as usize);
        if pml4_entry & 1 == 0 {
            return None;
        }
        let pdpt_entry = *((hhdm + (pml4_entry & 0x000f_ffff_ffff_f000)) as *const u64)
            .add(((virt >> 30) & 0x1ff) as usize);
        if pdpt_entry & 1 == 0 {
            return None;
        }
        let pd_entry = *((hhdm + (pdpt_entry & 0x000f_ffff_ffff_f000)) as *const u64)
            .add(((virt >> 21) & 0x1ff) as usize);
        if pd_entry & 1 == 0 {
            return None;
        }
        Some(
            *(((hhdm + (pd_entry & 0x000f_ffff_ffff_f000)) as *const u64)
                .add(((virt >> 12) & 0x1ff) as usize)),
        )
    }
}

fn build_segv_frame(
    user_rsp: u64,
    regs: *mut u64,
    cpu: *mut u64,
    fault_addr: u64,
    err: u64,
    handler: u64,
    restorer: u64,
) -> bool {
    let base = ((user_rsp.saturating_sub(FRAME_SIZE + 128)) & !0xf) - 8;
    let mc = 136 + 40;
    let mut sig = alloc::vec![0u8; FRAME_SIZE as usize];
    sig[0..8].copy_from_slice(&restorer.to_le_bytes());
    sig[8..12].copy_from_slice(&(SIGSEGV as u32).to_le_bytes());
    sig[16..20].copy_from_slice(&1u32.to_le_bytes());
    sig[24..32].copy_from_slice(&fault_addr.to_le_bytes());
    for index in 0..15usize {
        let value = unsafe { regs.add(index).read() };
        let offset = mc + index * 8;
        sig[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let rsp = unsafe { cpu.add(4).read() };
    let rip = unsafe { cpu.add(1).read() };
    let flags = unsafe { cpu.add(3).read() };
    sig[mc + 120..mc + 128].copy_from_slice(&rsp.to_le_bytes());
    sig[mc + 128..mc + 136].copy_from_slice(&rip.to_le_bytes());
    sig[mc + 136..mc + 144].copy_from_slice(&flags.to_le_bytes());
    sig[mc + 152..mc + 160].copy_from_slice(&err.to_le_bytes());
    sig[mc + 176..mc + 184].copy_from_slice(&fault_addr.to_le_bytes());
    if !crate::process::write_user_mem(task::current_process(), base, &sig) {
        return false;
    }
    unsafe {
        regs.add(8).write(SIGSEGV);
        regs.add(9).write(base + 8);
        regs.add(12).write(base + 136);
        regs.add(13).write(0);
        cpu.add(1).write(handler);
        cpu.add(3).write(0x202);
        cpu.add(4).write(base);
    }
    true
}

pub fn pfault_handler(regs: *mut u64, cpu: *mut u64) -> i64 {
    let err = unsafe { cpu.read() };
    let rip = unsafe { cpu.add(1).read() };
    let cs = unsafe { cpu.add(2).read() };
    let user_rsp = unsafe { cpu.add(4).read() };
    let address = x86_64::registers::control::Cr2::read()
        .map(|a| a.as_u64())
        .unwrap_or(0);
    let proc = task::current_process();
    let is_write = err & 2 != 0;
    let present_ro = is_write
        && pte_entry(address)
            .map(|pte| pte & 1 != 0 && pte & 2 == 0)
            .unwrap_or(false);
    if present_ro && cow_copy(address) {
        return 0;
    }
    if cs & 3 != 3 {
        if grow_stack(address) {
            return 0;
        }
        crate::arch::idt::kernel_fault_log(rip, cs, address, err);
    }
    if is_write && err & 1 == 0 && crate::process::vma_writable_at(proc, address) {
        let space = crate::process::space_of(proc);
        if let Some(mut mapper) = space.mapper() {
            let page = Page::<Size4KiB>::containing_address(VirtAddr::new(address & !0xfff));
            if mapper.translate_page(page).is_err()
                && let Some(zero_frame) = frame::alloc()
            {
                unsafe {
                    mapper
                        .map_to(
                            page,
                            zero_frame,
                            writable_flags(),
                            &mut crate::mem::frame::Adapter,
                        )
                        .expect("demand zero map")
                        .flush();
                    let zero = paging::phys_to_virt(zero_frame.start_address());
                    core::ptr::write_bytes(zero.as_u64() as *mut u8, 0, 0x1000);
                }
                crate::process::relax_parent_flags(address, writable_flags());
                return 0;
            }
        }
    }
    if grow_stack(address) {
        return 0;
    }
    log::info!(
        "pfault segv proc {} task {} fs {:#x} cs {:#x} rip {:#x} va {:#x} err {:#x} {} {}",
        proc,
        task::current_handle(),
        task::task_fs_base(task::current_handle()),
        cs,
        rip,
        address,
        err,
        crate::process::vma_desc(proc, address),
        crate::mem::aspace::describe_pte(address)
    );
    let (handler, restorer) = task::task_sigsegv_handler(proc);
    if handler > 1 {
        let built = build_segv_frame(user_rsp, regs, cpu, address, err, handler, restorer);
        if built {
            return 1;
        }
    }
    task::task_set_signal_death(proc, SIGSEGV as u8);
    crate::process::exit_process(proc, 0);
    unsafe { core::arch::asm!("sti") };
    task::exit_current(0)
}
