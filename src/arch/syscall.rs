use core::cell::UnsafeCell;
use core::slice;

use log::info;
use x86_64::VirtAddr;
use x86_64::registers::model_specific::{Efer, EferFlags, KernelGsBase, LStar, SFMask, Star};
use x86_64::registers::rflags::RFlags;

use crate::arch::{STACK_SIZE, Stack, gdt, qemu_exit, stack_top};
use crate::serial;

core::arch::global_asm!(
    ".globl _sys_entry",
    "_sys_entry:",
    "swapgs",
    "mov gs:0, rsp",
    "mov rsp, gs:8",
    "push rax",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "push rbx",
    "push rbp",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "mov rdi, qword ptr [rsp + 112]",
    "mov rsi, qword ptr [rsp + 80]",
    "mov rdx, qword ptr [rsp + 88]",
    "mov rcx, qword ptr [rsp + 96]",
    "mov r8, qword ptr [rsp + 56]",
    "mov r9, qword ptr [rsp + 72]",
    "mov rax, qword ptr [rsp + 64]",
    "push rax",
    "call sys_dispatch",
    "add rsp, 8",
    "mov qword ptr [rsp + 112], rax",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbp",
    "pop rbx",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "mov rsp, gs:0",
    "swapgs",
    "sysret",
);

unsafe extern "C" {
    fn _sys_entry();
}

const SYSRET_FMASK: u64 = 0x0025_7fd5;
const ENOSYS: i64 = -38;
const EFAULT: i64 = -14;
const USER_SPACE_END: u64 = 0x0000_8000_0000_0000;

static KERNEL_STACK: Stack<STACK_SIZE> = Stack([0; STACK_SIZE]);

#[allow(dead_code)]
struct PerCpuData {
    user_rsp: u64,
    kernel_rsp: u64,
}

struct PerCpu(UnsafeCell<PerCpuData>);

unsafe impl Sync for PerCpu {}

static PER_CPU: PerCpu = PerCpu(UnsafeCell::new(PerCpuData {
    user_rsp: 0,
    kernel_rsp: 0,
}));

pub fn init() {
    unsafe {
        (*PER_CPU.0.get()).kernel_rsp = stack_top(&KERNEL_STACK).as_u64();
        Efer::update(|flags| *flags |= EferFlags::SYSTEM_CALL_EXTENSIONS);
        let selectors = gdt::selectors();
        Star::write_raw(selectors.kernel_data.0, selectors.kernel_code.0);
        LStar::write(VirtAddr::from_ptr(_sys_entry as *const ()));
        SFMask::write(RFlags::from_bits_truncate(SYSRET_FMASK));
        KernelGsBase::write(VirtAddr::from_ptr(&PER_CPU));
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
    match sysno {
        1 => sys_write(a1, a2, a3),
        60 => sys_exit(a1),
        _ => ENOSYS,
    }
}

fn in_user_space(address: u64) -> bool {
    address < USER_SPACE_END
}

fn sys_write(fd: u64, buf: u64, count: u64) -> i64 {
    if fd != 1 && fd != 2 {
        return EFAULT;
    }
    if count == 0 {
        return 0;
    }
    if !in_user_space(buf) || !in_user_space(buf.wrapping_add(count - 1)) {
        return EFAULT;
    }
    let bytes = unsafe { slice::from_raw_parts(buf as *const u8, count as usize) };
    serial::write_bytes(bytes);
    count as i64
}

fn sys_exit(code: u64) -> i64 {
    info!("exit({})", code);
    qemu_exit((code & 0xff) as u8);
}
