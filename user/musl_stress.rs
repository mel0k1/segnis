use std::fs;

fn meminfo_used() -> u64 {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemUsed: ") {
            return rest.trim().trim_end_matches(" kB").parse().unwrap_or(0);
        }
    }
    0
}

fn main() {
    let iterations = 150u32;
    let mem_before = meminfo_used();
    let mut mismatches = 0u32;
    for index in 0..iterations {
        let payload = format!("stress payload {}\n", index);
        if fs::write("/ext4/STRESS.TXT", payload.as_bytes()).is_err() {
            mismatches += 1;
        }
        let pid = unsafe { fork() };
        if pid == 0 {
            let read_back = fs::read_to_string("/ext4/STRESS.TXT").unwrap_or_default();
            if read_back != payload {
                std::process::exit(200);
            }
            std::process::exit((index % 9 + 1) as i32);
        }
        let mut status = 0u32;
        let wait = unsafe { wait4(-1, &mut status) };
        if wait <= 0 {
            mismatches += 1;
            continue;
        }
        if (status >> 8) as u32 != index % 9 + 1 {
            mismatches += 1;
        }
        if index % 16 == 0 {
            let addr = unsafe { syscall6(9, 0, 256 * 4096, 3, 0x22, (-1i64) as u64, 0) };
            if addr > 0 {
                unsafe {
                    let buf = addr as *mut u8;
                    for page in 0..256usize {
                        buf.write_volatile(index as u8);
                        let _ = buf.add(page * 4096).read_volatile();
                    }
                    syscall2(11, addr as u64, 256 * 4096);
                }
            }
        }
    }
    let mem_after = meminfo_used();
    println!("stress done {} iters mismatches {}", iterations, mismatches);
    println!("stress mem {} -> {} kB", mem_before, mem_after);
    println!("stress frame delta {} kB", mem_after - mem_before);
    if mismatches == 0 && mem_after <= mem_before + 36000 {
        println!("stress ok");
    } else {
        std::process::exit(31);
    }
    std::process::exit(0);
}

unsafe fn fork() -> i64 {
    syscall1(57, 0) as i64
}

unsafe fn wait4(pid: i64, status: &mut u32) -> i64 {
    syscall4(61, (-1i64) as u64, status as *mut u32 as u64, 0) as i64
}

unsafe fn syscall1(n: u64, a: u64) -> i64 {
    let ret;
    core::arch::asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack)
    );
    ret
}

unsafe fn syscall2(n: u64, a: u64, b: u64) -> i64 {
    let ret;
    core::arch::asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a,
        in("rsi") b,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack)
    );
    ret
}

unsafe fn syscall4(n: u64, a: u64, b: u64, c: u64) -> i64 {
    let ret;
    core::arch::asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a,
        in("rsi") b,
        in("rdx") c,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack)
    );
    ret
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
