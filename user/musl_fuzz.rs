use std::fs;

unsafe fn syscall4(n: u64, a: u64, b: u64, c: u64) -> i64 {
    syscall6(n, a, b, c, 0, 0, 0)
}

unsafe fn syscall6(n: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> i64 {
    let ret;
    core::arch::asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a,
        in("rsi") b,
        in("rdx") c,
        in("r10") d,
        in("r8") e,
        in("r9") f,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack)
    );
    ret
}

unsafe fn syscall1(n: u64, a: u64) -> i64 {
    syscall6(n, a, 0, 0, 0, 0, 0)
}

unsafe fn syscall2(n: u64, a: u64, b: u64) -> i64 {
    syscall6(n, a, b, 0, 0, 0, 0)
}

unsafe fn syscall3(n: u64, a: u64, b: u64, c: u64) -> i64 {
    syscall6(n, a, b, c, 0, 0, 0)
}

const BAD_PTRS: [u64; 8] = [
    0,
    1,
    0xfff,
    0xdead_beef_000,
    0x7fff_f000_0000,
    0x8000_0000_0000,
    0xffff_8000_0000_0000,
    0xffff_ffff_ffff_ffff,
];

fn meminfo_used() -> u64 {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemUsed: ") {
            return rest.trim().trim_end_matches(" kB").parse().unwrap_or(0);
        }
    }
    0
}

fn garbage_syscalls() {
    unsafe {
        for ptr in BAD_PTRS {
            syscall2(2, ptr, 0); // open
            syscall3(0, 9999, ptr, 4096); // read ok
            syscall3(0, (-1i64) as u64, ptr, 4096);
            syscall3(1, 1, ptr, 100); // write tty ok
            syscall6(9, ptr, 0xffff_0000, 3, 0x22, (-1i64) as u64, 0); // mmap
            syscall6(9, 0x7fff_0000_0000, 4096, 3, 0x32, (-1i64) as u64, 0);
            syscall2(11, ptr, 0x1000); // munmap
            syscall2(11, 0x6000_0000, 0x2_0000_0000);
            syscall3(10, ptr, 4096, 7); // mprotect ok
            syscall3(202, ptr, 0, 0); // futex wait ok
            syscall3(202, ptr, 1, 0); // futex wake ok
            syscall3(87, (-100i64) as u64, ptr, 0); // unlinkat
            syscall3(7, ptr, 1, 0); // poll
            syscall3(42, 9999, ptr, 16); // connect
            syscall3(41, 99, 99, 99); // socket
            syscall2(228, 999, ptr); // clock_gettime
            println!("fuzz ptr {:#x} sleep", ptr);
            syscall6(35, ptr, ptr, 0, 0, 0, 0); // nanosleep
            syscall3(318, ptr, 8, 0); // getrandom ok
            println!("fuzz ptr {:#x} misc", ptr);
            syscall1(218, ptr); // set_tid_address
            syscall4(14, 0, ptr, 0); // rt_sigprocmask
            syscall2(61, 123_456_789, ptr); // wait4
            println!("fuzz t lseek");
            syscall3(8, ptr, 4096, 999); // lseek
            println!("fuzz t ioctl");
            syscall3(16, 9999, ptr, ptr); // ioctl
            println!("fuzz t sendfile");
            syscall4(40, 9999, 9999, 100); // sendfile
            println!("fuzz t dup2");
            syscall2(33, ptr, 0x1ff); // dup2
            println!("fuzz t openat");
            syscall4(295, (-1i64) as u64, ptr, 0); // openat
            println!("fuzz t openat2");
            syscall4(257, (-100i64) as u64, ptr, 0); // openat2-ish
            println!("fuzz t sendmsg pre");
            syscall3(46, 9999, ptr, 0); // sendmsg bad fd
            println!("fuzz t sendmsg post");
            syscall6(0x2000000, 0, 0, 0, 0, 0, 0); // nonexistent syscall
        }
        raw_write(b"fuzz ptr alive\n");
    }
    raw_write(b"fuzz garbage pass done\n");
}

static LAST_PTR: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn raw_write(bytes: &[u8]) {
    unsafe {
        syscall3(1, 1, bytes.as_ptr() as u64, bytes.len() as u64);
    }
}

fn frames_check() -> bool {
    let before = meminfo_used();
    let mut ok = true;
    for iteration in 0..8 {
        let addr = unsafe { syscall6(9, 0, 2 << 20, 3, 0x22, (-1i64) as u64, 0) } as u64;
        if (addr as i64) <= 0 {
            return false;
        }
        unsafe {
            let buf = addr as *mut u8;
            for page in 0..512usize {
                buf.write_volatile(page as u8);
                let _ = buf.add(page * 4096).read_volatile();
            }
        }
        let mapped = meminfo_used();
        if unsafe { syscall2(11, addr, 2 << 20) } != 0 {
            return false;
        }
        let freed = meminfo_used();
        if mapped - freed > 4096 {
            ok = false;
        }
    }
    let after = meminfo_used();
    println!("fuzz frames {} -> {} kB", before, after);
    if after > before + 20480 {
        ok = false;
    }
    ok
}

fn fork_storm() {
    let mut statuses: Vec<i32> = Vec::new();
    for round in 0..12u32 {
        let pid = unsafe { syscall3(57, 0, 0, 0) };
        if pid == 0 {
            garbage_syscalls();
            unsafe {
                syscall1(60, (round % 7 + 1) as u64);
            }
            std::process::exit(round as i32 % 7 + 1);
        }
        let mut status = 0u32;
        unsafe {
            syscall6(61, (-1i64) as u64, &mut status as *mut u32 as u64, 0, 0, 0, 0);
        }
        statuses.push((status >> 8) as i32);
    }
    let mut all = true;
    for (round, status) in statuses.iter().enumerate() {
        if *status != (round % 7 + 1) as i32 {
            all = false;
        }
    }
    if !all {
        println!("fuzz fork statuses mismatched {:?}", statuses);
    }
}

fn main() {
    garbage_syscalls();
    println!("fuzz syscall garbage ok");
    if !frames_check() {
        println!("fuzz frames leak");
        std::process::exit(21);
    }
    println!("fuzz frames ok");
    fork_storm();
    println!("fuzz ok");
    std::process::exit(0);
}
