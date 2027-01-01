use std::time::{Duration, Instant, SystemTime};

fn main() {
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(120));
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(120),
        "sleep too short {:?}",
        elapsed
    );
    assert!(elapsed < Duration::from_secs(3), "sleep too long {:?}", elapsed);
    let epoch = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap();
    assert!(
        epoch.as_secs() > 1_700_000_000,
        "bad epoch {}",
        epoch.as_secs()
    );
    println!(
        "time ok: epoch {} elapsed {}ms",
        epoch.as_secs(),
        elapsed.as_millis()
    );
    let vdso_clock = 0x7ff0_0000_0000u64 + u64::from_str_radix(env!("VDSO_CLOCK_OFF"), 16).unwrap();
    let vdso_clock_gettime: extern "C" fn(i64, *mut u64) -> i64 =
        unsafe { core::mem::transmute(vdso_clock) };
    let mut vts = [0u64; 2];
    let vret = vdso_clock_gettime(1, vts.as_mut_ptr());
    println!("vdso probe ret {} sec {} nsec {}", vret, vts[0], vts[1]);
    let mut ts = [0u64; 2];
    let code: i64;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") 228u64 => code,
            in("rdi") 1u64,
            in("rsi") ts.as_mut_ptr() as u64,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    println!(
        "clock probe code {} sec {} nsec {}",
        code, ts[0], ts[1]
    );
    if code != 0 {
        println!("clock probe failed");
    }
    std::process::exit(6);
}
