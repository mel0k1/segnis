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
use crate::process;
use crate::serial;
use crate::task;
use crate::task::current_process;

core::arch::global_asm!(
    ".globl _sys_entry",
    "_sys_entry:",
    "mov gs:0, rsp",
    "mov rsp, gs:8",
    "push rcx",
    "push 0x1b",
    "mov rcx, gs:0",
    "push rcx",
    "push r11",
    "push 0x23",
    "mov rcx, qword ptr [rsp + 32]",
    "push rcx",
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
    "mov rdi, rsp",
    "mov rsi, qword ptr [rsp + 96]",
    "mov rdx, qword ptr [rsp + 72]",
    "mov rcx, qword ptr [rsp + 80]",
    "mov r8, qword ptr [rsp + 88]",
    "mov r9, qword ptr [rsp + 48]",
    "mov r10, qword ptr [rsp + 56]",
    "push r10",
    "call sys_dispatch",
    "add rsp, 8",
    "mov qword ptr [rsp + 96], rax",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbp",
    "pop rbx",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rax",
    "pop rcx",
    "iretq",
);

unsafe extern "C" {
    fn _sys_entry();
}

const SYSRET_FMASK: u64 = 0x0025_7fd5;
const ENOSYS: i64 = -38;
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
    frame: *mut u64,
    sysno: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    _a4: u64,
    a5: u64,
) -> i64 {
    let _ = a5;
    match sysno {
        1 => sys_write(a1, a2, a3),
        2 => sys_open(a1),
        0 => sys_read(a1, a2, a3),
        3 => sys_close(a1),
        12 => sys_brk(a1),
        39 => sys_getpid(),
        57 => sys_fork(frame),
        60 => sys_exit(a1),
        61 => sys_wait4(a1 as i64, a2),
        _ => ENOSYS,
    }
}

fn sys_getpid() -> i64 {
    process::pid_of(current_process()) as i64
}

fn sys_exit(code: u64) -> i64 {
    process::exit_process(current_process(), code);
    task::exit_current(code)
}

fn sys_fork(frame: *mut u64) -> i64 {
    let context = task::ForkFrame::from_frame(frame);
    match process::fork(current_process(), &context) {
        Some(pid) => pid as i64,
        None => -12,
    }
}

fn sys_wait4(pid: i64, status_ptr: u64) -> i64 {
    let me = current_process();
    loop {
        if let Some((child_pid, code)) = process::reap_child(me, pid) {
            if status_ptr != 0 {
                let status = code << 8;
                unsafe { (status_ptr as *mut u32).write_volatile(status) };
            }
            return child_pid as i64;
        }
        if !process::has_children(me) {
            return -10;
        }
        crate::arch::time::sleep_ticks(1);
    }
}

fn sys_open(path: u64) -> i64 {
    let name = match read_user_str(path) {
        Ok(name) => name,
        Err(errno) => return errno,
    };
    match process::open(current_process(), name) {
        Some(fd) => fd as i64,
        None => -2,
    }
}

fn sys_read(fd: u64, buf: u64, count: u64) -> i64 {
    if count == 0 {
        return 0;
    }
    let Some(end) = buf.checked_add(count) else {
        return EFAULT;
    };
    if !(0x1000..=USER_SPACE_END).contains(&buf) || end > USER_SPACE_END {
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
    let bytes = unsafe { slice::from_raw_parts_mut(buf as *mut u8, count as usize) };
    process::read(current_process(), fd, bytes) as i64
}

fn sys_close(fd: u64) -> i64 {
    process::close(current_process(), fd)
}

fn sys_brk(addr: u64) -> i64 {
    process::brk(current_process(), VirtAddr::new(addr)) as i64
}

fn read_user_str(path: u64) -> Result<&'static str, i64> {
    if !(0x1000..=USER_SPACE_END).contains(&path) {
        return Err(EFAULT);
    }
    let mapper = paging::init(paging::hhdm_offset());
    if mapper.translate_addr(VirtAddr::new(path)).is_none() {
        return Err(EFAULT);
    }
    let mut length = 0usize;
    while length < 256 {
        let byte = unsafe { *((path + length as u64) as *const u8) };
        if byte == 0 {
            break;
        }
        length += 1;
    }
    let bytes = unsafe { slice::from_raw_parts(path as *const u8, length) };
    match core::str::from_utf8(bytes) {
        Ok(name) => Ok(name),
        Err(_) => Err(EFAULT),
    }
}

fn sys_write(fd: u64, buf: u64, count: u64) -> i64 {
    if count == 0 {
        return 0;
    }
    let Some(end) = buf.checked_add(count) else {
        return EFAULT;
    };
    if !(0x1000..=USER_SPACE_END).contains(&buf) || end > USER_SPACE_END {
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
    if fd == 1 || fd == 2 {
        crate::tty::write_bytes(bytes);
        serial::write_bytes(bytes);
        return count as i64;
    }
    process::write(current_process(), fd, bytes)
}
