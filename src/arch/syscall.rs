use core::slice;

use x86_64::VirtAddr;
use x86_64::registers::control::Cr4;
use x86_64::registers::control::Cr4Flags;
use x86_64::registers::model_specific::{
    Efer, EferFlags, GsBase, KernelGsBase, LStar, SFMask, Star,
};
use x86_64::registers::rflags::RFlags;
use x86_64::structures::paging::Translate;

use crate::arch::{gdt, percpu};
use crate::mem::paging;
use crate::serial;
use crate::task;

core::arch::global_asm!(
    ".globl _sys_entry",
    "_sys_entry:",
    "mov gs:0, rsp",
    "mov rsp, gs:8",
    "push rcx",
    "push rax",
    "push rdx",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push rbx",
    "push rbp",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "push 0x1b",
    "mov rcx, gs:0",
    "push rcx",
    "push r11",
    "push 0x23",
    "mov rcx, qword ptr [rsp + 104]",
    "push rcx",
    "mov rdi, qword ptr [rsp + 144]",
    "mov rsi, qword ptr [rsp + 120]",
    "mov rdx, qword ptr [rsp + 128]",
    "mov rcx, qword ptr [rsp + 136]",
    "mov r8, qword ptr [rsp + 96]",
    "mov r9, qword ptr [rsp + 112]",
    "mov r10, qword ptr [rsp + 104]",
    "push r10",
    "call sys_dispatch",
    "add rsp, 8",
    "mov rcx, qword ptr [rsp + 40]",
    "mov rax, qword ptr [rsp + 48]",
    "mov rdx, qword ptr [rsp + 56]",
    "mov rsi, qword ptr [rsp + 64]",
    "mov rdi, qword ptr [rsp + 72]",
    "mov r8, qword ptr [rsp + 80]",
    "mov r9, qword ptr [rsp + 88]",
    "mov r10, qword ptr [rsp + 96]",
    "mov rbx, qword ptr [rsp + 104]",
    "mov rbp, qword ptr [rsp + 112]",
    "mov r12, qword ptr [rsp + 120]",
    "mov r13, qword ptr [rsp + 128]",
    "mov r14, qword ptr [rsp + 136]",
    "mov r15, qword ptr [rsp + 144]",
    "iretq",
);

unsafe extern "C" {
    fn _sys_entry();
}

const SYSRET_FMASK: u64 = 0x0025_7fd5;
const ENOSYS: i64 = -38;
const EBADF: i64 = -9;
const EFAULT: i64 = -14;
const USER_SPACE_END: u64 = 0x0000_8000_0000_0000;

pub fn init_local(cpu: usize) {
    unsafe {
        Efer::update(|flags| {
            *flags |= EferFlags::SYSTEM_CALL_EXTENSIONS | EferFlags::NO_EXECUTE_ENABLE;
        });
        Cr4::update(|flags| {
            flags.remove(Cr4Flags::SUPERVISOR_MODE_ACCESS_PREVENTION);
        });
        let selectors = gdt::selectors(cpu);
        Star::write_raw(selectors.kernel_data.0, selectors.kernel_code.0);
        LStar::write(VirtAddr::from_ptr(_sys_entry as *const ()));
        SFMask::write(RFlags::from_bits_truncate(SYSRET_FMASK));
        KernelGsBase::write(VirtAddr::from_ptr(
            percpu::by_cpu(cpu) as *const percpu::PerCpu
        ));
        GsBase::write(VirtAddr::from_ptr(
            percpu::by_cpu(cpu) as *const percpu::PerCpu
        ));
    }
}

#[unsafe(no_mangle)]
extern "C" fn sys_dispatch(
    sysno: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
) -> i64 {
    let _ = (a4, a5, a6);
    log::info!(
        "syscall {} cpu {} ({:#x}, {:#x}, {:#x})",
        sysno,
        percpu::current().id,
        a1,
        a2,
        a3
    );
    match sysno {
        1 => sys_write(a1, a2, a3),
        39 => sys_getpid(),
        60 => sys_exit(a1),
        _ => ENOSYS,
    }
}

fn sys_getpid() -> i64 {
    (percpu::current().sched.running.unwrap_or(0) + 1) as i64
}

fn sys_exit(code: u64) -> i64 {
    task::exit_current(code)
}

fn sys_write(fd: u64, buf: u64, count: u64) -> i64 {
    if fd != 1 && fd != 2 {
        return EBADF;
    }
    if count == 0 {
        return 0;
    }
    let Some(end) = buf.checked_add(count) else {
        return EFAULT;
    };
    if buf < 0x1000 || end > USER_SPACE_END {
        return EFAULT;
    }
    let mapper = paging::init(paging::hhdm_offset());
    let first = buf & !0xfff;
    let last = (end - 1) & !0xfff;
    let mut page = first;
    while page <= last {
        if mapper.translate_addr(VirtAddr::new(page)).is_none() {
            return EFAULT;
        }
        page += 0x1000;
    }
    let bytes = unsafe { slice::from_raw_parts(buf as *const u8, count as usize) };
    serial::write_bytes(bytes);
    count as i64
}
