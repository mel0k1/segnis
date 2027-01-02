use std::time::{Duration, Instant, SystemTime};

unsafe fn read_u64(addr: u64) -> u64 {
    (addr as *const u64).read_volatile()
}

unsafe fn read_u32(addr: u64) -> u32 {
    (addr as *const u32).read_volatile()
}

unsafe fn read_u16(addr: u64) -> u16 {
    (addr as *const u16).read_volatile()
}

fn vdso_sym(base: u64, name: &str) -> u64 {
    unsafe {
        let phoff = read_u64(base + 0x20);
        let phentsize = read_u16(base + 0x36) as u64;
        let phnum = read_u16(base + 0x38) as u64;
        let mut dynamic = 0u64;
        for index in 0..phnum {
            let ph = base + phoff + index * phentsize;
            if read_u32(ph) == 2 {
                dynamic = base + read_u64(ph + 16);
                break;
            }
        }
        println!(
            "vdso dyn phoff {} phentsize {} phnum {} dynamic {:#x}",
            phoff, phentsize, phnum, dynamic
        );
        if dynamic == 0 {
            return base;
        }
        let mut symtab = 0u64;
        let mut strtab = 0u64;
        let mut hash = 0u64;
        let mut tag = 1u64;
        let mut off = 0u64;
        while tag != 0 {
            tag = read_u64(dynamic + off);
            let value = read_u64(dynamic + off + 8);
            match tag {
                4 => hash = value,
                5 => strtab = value,
                6 => symtab = value,
                _ => {}
            }
            off += 16;
        }
        if symtab == 0 || strtab == 0 || hash == 0 {
            return base;
        }
        let nchain = read_u64(base + hash + 4);
        for index in 0..nchain.min(4096) {
            let sym = base + symtab + index * 24;
            let st_name = read_u32(sym);
            if st_name == 0 {
                continue;
            }
            let mut name_addr = base + strtab + st_name as u64;
            let mut matched = true;
            for expected in name.bytes() {
                if read_u32(name_addr & !3) == 0 {
                    matched = false;
                    break;
                }
                let byte = (name_addr as *const u8).read_volatile();
                if byte != expected {
                    matched = false;
                    break;
                }
                name_addr += 1;
            }
            if matched {
                let terminator = (name_addr as *const u8).read_volatile();
                if terminator == 0 {
                    let st_value = read_u64(sym + 8);
                    if st_value != 0 {
                        return base + st_value;
                    }
                }
            }
        }
        base
    }
}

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
    let vdso_clock = 0x7ff0_0000_0000u64;
    let fn_addr = vdso_sym(vdso_clock, "__vdso_clock_gettime");
    let mut prologue = [0u8; 8];
    unsafe {
        for (index, byte) in prologue.iter_mut().enumerate() {
            *byte = ((fn_addr + index as u64) as *const u8).read_volatile();
        }
    }
    let known = prologue.starts_with(&[0x48, 0x8d, 0x3d])
        || prologue.starts_with(&[0x55])
        || prologue.starts_with(&[0x48, 0x89]);
    println!(
        "vdso probe more {:02x?} {:02x?}",
        &prologue,
        {
            let mut tail = [0u8; 8];
            unsafe {
                for (index, byte) in tail.iter_mut().enumerate() {
                    *byte = ((fn_addr + 8 + index as u64) as *const u8).read_volatile();
                }
            }
            tail
        }
    );
    println!("vdso probe addr {:#x} bytes {:02x?}", fn_addr, prologue);
    if known {
        let vdso_clock_gettime: extern "C" fn(i64, *mut u64) -> i64 =
            unsafe { core::mem::transmute(fn_addr) };
        let mut vts = [0u64; 2];
        let vret = vdso_clock_gettime(1, vts.as_mut_ptr());
        println!("vdso probe ret {} sec {} nsec {}", vret, vts[0], vts[1]);
    }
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
