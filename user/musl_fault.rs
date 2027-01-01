#![no_std]
#![no_main]

use core::arch::asm;

const O_RDWR: u64 = 2;
const SA_RESTORER: u64 = 0x0400_0000;

#[repr(C)]
struct SigAction {
    handler: u64,
    flags: u64,
    restorer: u64,
    mask: u64,
}

unsafe fn syscall1(n: u64, a: u64) -> i64 {
    let ret: i64;
    asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a,
        lateout("rcx") _, lateout("r11") _,
        options(nostack)
    );
    ret
}

unsafe fn syscall3(n: u64, a: u64, b: u64, c: u64) -> i64 {
    let ret: i64;
    asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a, in("rsi") b, in("rdx") c,
        lateout("rcx") _, lateout("r11") _,
        options(nostack)
    );
    ret
}

unsafe fn syscall4(n: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let ret: i64;
    asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d,
        lateout("rcx") _, lateout("r11") _,
        options(nostack)
    );
    ret
}

unsafe fn open_rw(path: &[u8]) -> i64 {
    let mut name = [0u8; 64];
    name[..path.len()].copy_from_slice(path);
    syscall3(2, name.as_ptr() as u64, O_RDWR, 0)
}

unsafe fn expect_fd(result: i64) -> Option<i64> {
    if result < 0 { None } else { Some(result) }
}

fn contains(buf: &[u8], needle: &[u8]) -> bool {
    buf.windows(needle.len()).any(|w| w == needle)
}

static MEMTOTAL: &[u8] = b"MemTotal";
static FAULTBIN: &[u8] = b"FAULT.BIN";
static MAPSTACK: &[u8] = b"[stack]";
static OK_DEVS: &[u8] = b"devnull ok\n";
static OK_PROCFS: &[u8] = b"procfs ok\n";
static OK_COW: &[u8] = b"cow ok\n";
static OK_SEGV: &[u8] = b"segv ok\n";
static OK_DEATH: &[u8] = b"segv death ok\n";
static HANDLER_MSG: &[u8] = b"segv handler ok\n";

static mut BUF: [u8; 1024] = [0; 1024];
static mut COW: [u64; 8] = [0; 8];

fn emit(msg: &[u8]) {
    unsafe {
        syscall3(1, 1, msg.as_ptr() as u64, msg.len() as u64);
    }
}

extern "C" fn segv_handler(_sig: i32) {
    emit(HANDLER_MSG);
    unsafe {
        syscall1(60, 17);
    }
}

fn test_devices() -> bool {
    unsafe {
        let Some(nullfd) = expect_fd(open_rw(b"/dev/null")) else {
            return false;
        };
        if syscall3(1, nullfd as u64, b"x".as_ptr() as u64, 1) != 1 {
            return false;
        }
        if syscall3(0, nullfd as u64, core::ptr::addr_of_mut!(BUF) as u64, 16) != 0 {
            return false;
        }
        syscall1(3, nullfd as u64);
        let Some(zerofd) = expect_fd(open_rw(b"/dev/zero")) else {
            return false;
        };
        if syscall3(0, zerofd as u64, core::ptr::addr_of_mut!(BUF) as u64, 16) != 16 || BUF[7] != 0 {
            return false;
        }
        syscall1(3, zerofd as u64);
        let Some(randfd) = expect_fd(open_rw(b"/dev/urandom")) else {
            return false;
        };
        if syscall3(0, randfd as u64, core::ptr::addr_of_mut!(BUF) as u64, 16) != 16 {
            return false;
        }
        syscall1(3, randfd as u64);
    }
    true
}

fn test_procfs() -> bool {
    unsafe {
        let paths: [&[u8]; 4] = [
            b"/proc/meminfo\0",
            b"/proc/self/cmdline\0",
            b"/proc/self/maps\0",
            b"/proc/self/exe\0",
        ];
        for path in paths {
            let Some(fd) = expect_fd(open_rw(path)) else {
                return false;
            };
            let count = syscall3(0, fd as u64, core::ptr::addr_of_mut!(BUF) as u64, 1024);
            syscall1(3, fd as u64);
            if count <= 0 {
                return false;
            }
            let data = &BUF[..count as usize];
            let ok = match path {
                p if p.starts_with(b"/proc/meminfo") => contains(data, MEMTOTAL),
                p if p.starts_with(b"/proc/self/cmdline") => contains(data, FAULTBIN),
                p if p.starts_with(b"/proc/self/maps") => {
                    contains(data, MAPSTACK) && contains(data, b"-")
                }
                _ => contains(data, FAULTBIN),
            };
            if !ok {
                return false;
            }
        }
    }
    true
}

fn test_cow() -> bool {
    unsafe {
        for (index, slot) in core::ptr::addr_of_mut!(COW).as_mut().unwrap().iter_mut().enumerate() {
            *slot = 0x1000 + index as u64;
        }
        let pid = syscall3(57, 17, 0, 0);
        if pid == 0 {
            COW[0] = 0xDEAD_BEEF;
            let intact = COW[1] == 0x1001 && COW[7] == 0x1007;
            syscall1(60, if intact { 0 } else { 1 });
        }
        if pid <= 0 {
            return false;
        }
        let mut status: i32 = -1;
        let waited = syscall4(61, pid as u64, &mut status as *mut i32 as u64, 0, 0);
        if waited != pid || status != 0 {
            return false;
        }
        COW[0] == 0x1000 && COW[1] == 0x1001 && COW[7] == 0x1007
    }
}

fn test_segv_handler() -> bool {
    unsafe {
        let pid = syscall3(57, 17, 0, 0);
        if pid == 0 {
            let act = SigAction {
                handler: segv_handler as *const () as u64,
                flags: SA_RESTORER,
                restorer: 0,
                mask: 0,
            };
            syscall3(13, 11, &act as *const SigAction as u64, 0);
            core::ptr::null_mut::<u64>().write_volatile(1);
            syscall1(60, 9);
        }
        if pid <= 0 {
            return false;
        }
        let mut status: i32 = -1;
        let waited = syscall4(61, pid as u64, &mut status as *mut i32 as u64, 0, 0);
        waited == pid && status == 17 << 8
    }
}

fn test_segv_death() -> bool {
    unsafe {
        let pid = syscall3(57, 17, 0, 0);
        if pid == 0 {
            core::ptr::null_mut::<u64>().write_volatile(1);
            syscall1(60, 9);
        }
        if pid <= 0 {
            return false;
        }
        let mut status: i32 = -1;
        let waited = syscall4(61, pid as u64, &mut status as *mut i32 as u64, 0, 0);
        waited == pid && status == 11
    }
}

#[no_mangle]
extern "C" fn main(_argc: i32, _argv: *const *const u8) -> i32 {
    if test_devices() {
        emit(OK_DEVS);
    }
    if test_procfs() {
        emit(OK_PROCFS);
    }
    if test_cow() {
        emit(OK_COW);
    }
    if test_segv_handler() {
        emit(OK_SEGV);
    }
    if test_segv_death() {
        emit(OK_DEATH);
    }
    0
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
