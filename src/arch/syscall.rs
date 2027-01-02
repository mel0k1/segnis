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
use crate::net::TcpState;
use crate::process;
use crate::serial;
use crate::task;
use crate::task::current_process;
use alloc::string::String;
use alloc::vec::Vec;

core::arch::global_asm!(
    ".globl _sys_entry",
    "_sys_entry:",
    "mov gs:0, rsp",
    "mov rsp, gs:16",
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
    "mov r10, qword ptr [rsp + 64]",
    "mov r11, qword ptr [rsp + 56]",
    "push r11",
    "push r10",
    "call sys_dispatch",
    "add rsp, 16",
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
const USER_SPACE_END: u64 = 0x0000_7fff_ffff_f000;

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
    a4: u64,
    a5: u64,
    a6: u64,
) -> i64 {
    let result = match sysno {
        1 => sys_write(a1, a2, a3),
        2 => sys_open(a1, a2),
        0 => sys_read(a1, a2, a3),
        3 => sys_close(a1),
        4 => sys_stat(a1, a2),
        5 => sys_fstat(a1, a2),
        8 => sys_lseek(a1, a2 as i64, a3),
        35 => sys_nanosleep(a1, a2),
        36 => sys_getitimer(a1, a2),
        38 => sys_setitimer(a1, a2, a3),
        283 => sys_timerfd_create(a1, a2),
        286 => sys_timerfd_settime(a1, a2, a3, a4),
        287 => sys_timerfd_gettime(a1, a2),
        96 => sys_gettimeofday(a1, a2),
        201 => sys_time(a1),
        228 => sys_clock_gettime(a1, a2),
        232 => sys_epoll_wait(a1, a2, a3, a4 as i64),
        233 => sys_epoll_ctl(a1, a2, a3, a4),
        291 => sys_epoll_create1(a1),
        230 => sys_clock_nanosleep(a1, a2, a3, a4),
        79 => sys_getcwd(a1, a2),
        80 => sys_chdir(a1),
        257 => sys_openat(a1, a2, a3),
        262 => sys_newfstatat(a1, a2, a3, a4),
        332 => sys_statx(a1, a2, a3, a4, a5),
        12 => sys_brk(a1),
        16 => sys_ioctl(a1, a2, a3),
        17 => sys_pread(a1, a2, a3, a4),
        18 => sys_pwrite(a1, a2, a3, a4),
        19 => sys_readv(a1, a2, a3),
        20 => sys_writev(a1, a2, a3),
        72 => sys_fcntl(a1, a2, a3),
        82 => sys_rename_at(-100i64 as u64, a1, -100i64 as u64, a2),
        83 => sys_mkdir(a1),
        84 => sys_rmdir(a1),
        217 => sys_getdents64(a1, a2, a3),
        258 => sys_mkdirat(a1, a2),
        326 => sys_copy_file_range(a1, a2, a3, a4, a5, a6),
        263 => sys_unlinkat(a1, a2, a3),
        264 => sys_rename_at(a1, a2, a3, a4),
        316 => sys_rename_at(a1, a2, a3, a4),
        292 => sys_dup3(a1, a2, a3),
        273 | 274 => 0, // set/get robust list
        293 => 0,       // rseq
        435 => -38,     // clone3: force fallback to clone
        446 => 0,       // close_range
        39 => sys_getpid(),
        9 => sys_mmap(a1, a2, a3, a4, a5, a6),
        10 => sys_mprotect(a1, a2, a3),
        11 => sys_munmap(a1, a2),
        41 => sys_socket(a1, a2),
        44 => sys_sendto(a1, a2, a3, a5, a6),
        45 => sys_recvfrom(a1, a2, a3, a5, a6),

        42 => sys_connect(a1, a2, a3),
        43 => sys_accept(a1, a2, a3),
        46 => sys_sendmsg(a1, a2),
        47 => sys_recvmsg(a1, a2),
        48 => sys_shutdown(a1, a2),
        50 => sys_listen(a1, a2),
        51 => sys_getsockname(a1, a2, a3),
        52 => sys_getpeername(a1, a2, a3),
        288 => sys_accept4(a1, a2, a3, a4),
        49 => sys_bind(a1, a2, a3),
        22 => sys_pipe(a1),
        32 => sys_dup(a1),
        33 => sys_dup2(a1, a2),
        40 => sys_sendfile(a1, a2, a3, a4),
        13 => sys_rt_sigaction(a1, a2, a3),
        14 => sys_rt_sigprocmask(a1, a2, a3),
        15 => sys_rt_sigreturn(frame),
        62 => sys_kill(a1 as i64, a2),
        218 => sys_set_tid_address(a1),
        109 => sys_setpgid(a1 as i64, a2 as i64),
        113 => sys_setsid(),
        132 => sys_getpgid(a1 as i64),
        147 => sys_getsid(a1 as i64),
        158 => sys_arch_prctl(a1, a2),
        7 => sys_poll(a1, a2),
        87 => sys_unlinkat(-100i64 as u64, a1, 0),
        90..=94 => 0,
        131 => sys_tgkill(a1 as i64, a2 as i64, a3),
        186 => sys_gettid(),
        200 => sys_tkill(a1 as i64, a2),
        202 => sys_futex(a1, a2, a3),
        231 => sys_exit(a1),
        318 => sys_getrandom(a1, a2),
        56 => sys_clone(frame, a1, a2, a3, a4, a5),
        57 => sys_fork(frame),
        59 => sys_execve(frame, a1, a2, a3),
        60 => sys_exit(a1),
        61 => sys_wait4(a1 as i64, a2),
        _ => {
            if sysno > 0xffff {
                log::info!("syscall weird {sysno:#x}");
            }
            ENOSYS
        }
    };
    deliver_signals(frame);
    result
}

fn deliver_signals(frame: *mut u64) -> i64 {
    loop {
        let me = current_process();
        process::poll_itimers(me);
        match process::take_signal(me) {
            Some(process::SigDispatch::Ignore) => continue,
            Some(process::SigDispatch::Death) => {
                process::exit_process(me, 0);
                task::exit_current(0);
            }
            Some(process::SigDispatch::Handler(sig, handler, restorer)) => {
                let user_rsp = unsafe { frame.add(17).read() };
                const FRAME_SIZE: u64 = 440;
                let base = ((user_rsp.saturating_sub(FRAME_SIZE + 128)) & !0xF) - 8;
                let mut saved = [0u64; 18];
                for (index, slot) in saved.iter_mut().enumerate() {
                    *slot = unsafe { frame.add(index).read() };
                }
                let frame_bytes = build_sigframe(sig, restorer, &saved);
                if !process::write_user_mem(me, base, &frame_bytes) {
                    process::exit_process(me, 0);
                    task::exit_current(0);
                }
                unsafe {
                    frame.add(14).write(handler);
                    frame.add(9).write(sig);
                    frame.add(10).write(base + 8);
                    frame.add(11).write(base + 136);
                    frame.add(16).write(0x202);
                    frame.add(17).write(base);
                    frame.add(12).write(0);
                }
                return sig as i64;
            }
            None => return 0,
        }
    }
}

fn put(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn build_sigframe(sig: u64, restorer: u64, saved: &[u64; 18]) -> alloc::vec::Vec<u8> {
    let mut frame = alloc::vec![0u8; 440];
    put(&mut frame, 0, restorer);
    frame[8..12].copy_from_slice(&(sig as u32).to_le_bytes());
    let mc = 136 + 40;
    put(&mut frame, mc, saved[8]);
    put(&mut frame, mc + 8, saved[7]);
    put(&mut frame, mc + 16, saved[6]);
    put(&mut frame, mc + 24, 0);
    put(&mut frame, mc + 32, saved[3]);
    put(&mut frame, mc + 40, saved[2]);
    put(&mut frame, mc + 48, saved[1]);
    put(&mut frame, mc + 56, saved[0]);
    put(&mut frame, mc + 64, saved[9]);
    put(&mut frame, mc + 72, saved[10]);
    put(&mut frame, mc + 80, saved[4]);
    put(&mut frame, mc + 88, saved[5]);
    put(&mut frame, mc + 96, saved[11]);
    put(&mut frame, mc + 104, saved[12]);
    put(&mut frame, mc + 112, saved[13]);
    put(&mut frame, mc + 120, saved[17]);
    put(&mut frame, mc + 128, saved[14]);
    frame
}

fn sys_mprotect(addr: u64, length: u64, prot: u64) -> i64 {
    if length > 0x2000 {
        log::info!("mprotect {:#x} len {:#x} prot {:#x}", addr, length, prot);
    }
    process::mprotect(current_process(), addr, length, prot)
}

const CLONE_VM: u64 = 0x0000_0100;
const CLONE_SETTLS: u64 = 0x0008_0000;

fn sys_clone(frame: *mut u64, flags: u64, stack: u64, ptid: u64, ctid: u64, tls: u64) -> i64 {
    let context = task::ForkFrame::from_frame(frame);
    if flags & CLONE_VM != 0 {
        let spawn = task::ThreadSpawn {
            stack,
            tls,
            set_tls: flags & CLONE_SETTLS != 0,
            ctid,
            ptid,
        };
        return match task::spawn_thread_child(&context, current_process(), &spawn) {
            Some(handle) => handle as i64,
            None => -12,
        };
    }
    match process::fork(current_process(), &context) {
        Some(pid) => pid as i64,
        None => -12,
    }
}

fn sys_set_tid_address(ptr: u64) -> i64 {
    let safe_ptr = if user_range(ptr, 4) { ptr } else { 0 };
    task::task_set_clear_tid(task::current_handle(), safe_ptr);
    task::current_handle() as i64
}

fn sys_arch_prctl(code: u64, addr: u64) -> i64 {
    match code {
        0x1002 => {
            if !user_range(addr, 1) {
                return EFAULT;
            }
            task::task_set_fs_base(task::current_handle(), addr);
            process::set_fs_base(task::current_process(), addr);
            x86_64::registers::model_specific::FsBase::write(VirtAddr::new(addr));
            0
        }
        0x1003 => {
            if !user_range(addr, 8) || !user_mapped(addr, 8) {
                return EFAULT;
            }
            unsafe {
                (addr as *mut u64).write_volatile(task::task_fs_base(task::current_handle()))
            };
            0
        }
        _ => -22,
    }
}

fn sys_getdents64(fd: u64, buf: u64, count: u64) -> i64 {
    const ENOTDIR: i64 = -20;
    let me = current_process();
    let source = match process::fd_source(me, fd) {
        Some(source) => source,
        None => return EBADF,
    };
    let path = match source {
        crate::fs::vfs::FileSource::Dir(path) => path,
        _ => return ENOTDIR,
    };
    if !user_range(buf, count) {
        return EFAULT;
    }
    let entries = match crate::fs::vfs::list_dir(&path) {
        Some(entries) => entries,
        None => return -2,
    };
    let cursor = process::fd_offset(me, fd).unwrap_or(0) as usize;
    let mut pos = 0u64;
    let mut consumed = 0usize;
    for (index, (name, ino, is_dir)) in entries.iter().enumerate().skip(cursor) {
        let name_bytes = name.as_bytes();
        let reclen = (19 + name_bytes.len() + 1).div_ceil(8) * 8;
        if pos + reclen as u64 > count {
            break;
        }
        unsafe {
            ((buf + pos) as *mut u64).write_volatile(*ino);
            ((buf + pos + 8) as *mut u64).write_volatile((index + 1) as u64);
            ((buf + pos + 16) as *mut u16).write_volatile(reclen as u16);
            ((buf + pos + 18) as *mut u8).write_volatile(if *is_dir { 4 } else { 8 });
            core::ptr::copy_nonoverlapping(
                name_bytes.as_ptr(),
                (buf + pos + 19) as *mut u8,
                name_bytes.len(),
            );
            ((buf + pos + 19 + name_bytes.len() as u64) as *mut u8).write_volatile(0);
        }
        pos += reclen as u64;
        consumed += 1;
    }
    if consumed > 0 {
        let _ = process::fd_seek(me, fd, (cursor + consumed) as u64);
    }
    pos as i64
}

fn dir_op_paths(
    dirfd_old: u64,
    old_ptr: u64,
    dirfd_new: u64,
    new_ptr: u64,
) -> Option<(alloc::string::String, alloc::string::String)> {
    let old_raw = match read_user_str(old_ptr) {
        Ok(path) => path,
        Err(_) => return None,
    };
    let new_raw = match read_user_str(new_ptr) {
        Ok(path) => path,
        Err(_) => return None,
    };
    let old = resolve_at(dirfd_old as i64, old_raw)?;
    let new = resolve_at(dirfd_new as i64, new_raw)?;
    Some((old, new))
}

fn mkdir_resolved(resolved: &str) -> i64 {
    if crate::fs::vfs::mkdir(resolved) {
        0
    } else {
        -17
    }
}

fn sys_mkdir(path_ptr: u64) -> i64 {
    let raw = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let resolved = match resolve_at(-100, raw) {
        Some(resolved) => resolved,
        None => return -2,
    };
    mkdir_resolved(&resolved)
}

fn sys_mkdirat(dirfd: u64, path_ptr: u64) -> i64 {
    let raw = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let resolved = match resolve_at(dirfd as i64, raw) {
        Some(resolved) => resolved,
        None => return -2,
    };
    mkdir_resolved(&resolved)
}

fn sys_rmdir(path_ptr: u64) -> i64 {
    let raw = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let resolved = match resolve_at(-100, raw) {
        Some(resolved) => resolved,
        None => return -2,
    };
    if crate::fs::vfs::unlink(&resolved, true) {
        0
    } else {
        -17
    }
}

fn sys_unlinkat(dirfd: u64, path_ptr: u64, flags: u64) -> i64 {
    log::info!(
        "sys_unlinkat dirfd {} ptr {:x} flags {}",
        dirfd as i64,
        path_ptr,
        flags
    );
    let raw = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => {
            log::info!("sys_unlinkat read_user_str errno {}", errno);
            return errno;
        }
    };
    let resolved = match resolve_at(dirfd as i64, raw) {
        Some(resolved) => resolved,
        None => {
            log::info!("sys_unlinkat resolve failed {}", raw);
            return -2;
        }
    };
    if crate::fs::vfs::unlink(&resolved, flags & 0x200 != 0) {
        0
    } else {
        -17
    }
}

fn sys_rename_at(dirfd_old: u64, old_ptr: u64, dirfd_new: u64, new_ptr: u64) -> i64 {
    let Some((old, new)) = dir_op_paths(dirfd_old, old_ptr, dirfd_new, new_ptr) else {
        return -2;
    };
    if crate::fs::vfs::rename(&old, &new) {
        0
    } else {
        -17
    }
}

fn sys_copy_file_range(
    fd_in: u64,
    off_in: u64,
    fd_out: u64,
    off_out: u64,
    count: u64,
    _flags: u64,
) -> i64 {
    let me = current_process();
    let Some(in_source) = process::fd_source(me, fd_in) else {
        return EBADF;
    };
    let mut out_source = match process::fd_source(me, fd_out) {
        Some(source) => source,
        None => return EBADF,
    };
    let read_offset: u64 = if off_in != 0 {
        if !user_range(off_in, 8) || !user_mapped(off_in, 8) {
            return EFAULT;
        }
        unsafe { (off_in as *const u64).read_volatile() }
    } else {
        process::fd_offset(me, fd_in).unwrap_or(0)
    };
    let write_offset: u64 = if off_out != 0 {
        if !user_range(off_out, 8) || !user_mapped(off_out, 8) {
            return EFAULT;
        }
        unsafe { (off_out as *const u64).read_volatile() }
    } else {
        process::fd_offset(me, fd_out).unwrap_or(0)
    };
    let mut transferred: i64 = 0;
    let mut cursor = read_offset;
    let mut target = write_offset;
    while transferred < count as i64 {
        let want = ((count - transferred as u64) as usize).min(512);
        let mut chunk = alloc::vec![0u8; want];
        let got = crate::fs::vfs::read(&in_source, cursor as usize, &mut chunk, false);
        if got <= 0 {
            break;
        }
        let got = got as usize;
        let written = crate::fs::vfs::write(&mut out_source, target as usize, &chunk[..got], false);
        if written != got {
            break;
        }
        cursor += got as u64;
        target += got as u64;
        transferred += got as i64;
    }
    if off_in != 0 {
        unsafe { (off_in as *mut u64).write_volatile(cursor) };
    } else {
        let _ = process::fd_seek(me, fd_in, cursor);
    }
    if off_out != 0 {
        unsafe { (off_out as *mut u64).write_volatile(target) };
    } else {
        let _ = process::fd_seek(me, fd_out, target);
    }
    transferred
}

fn write_timespec(buf: u64, sec: u64, nsec: u64) -> bool {
    if !user_range(buf, 16) || !user_mapped(buf, 16) {
        return false;
    }
    unsafe {
        (buf as *mut u64).write_volatile(sec);
        ((buf + 8) as *mut u64).write_volatile(nsec);
    }
    true
}

fn user_mapped(buf: u64, count: u64) -> bool {
    if count == 0 {
        return true;
    }
    let Some(end) = buf.checked_add(count) else {
        return false;
    };
    if !(0x1000..=USER_SPACE_END).contains(&buf) || end > USER_SPACE_END {
        return false;
    }
    let mapper = paging::init(paging::hhdm_offset());
    let first = buf & !0xfff;
    let last = (end - 1) & !0xfff;
    let mut page = first;
    while page <= last {
        if mapper.translate_addr(VirtAddr::new(page)).is_none() {
            return false;
        }
        page += 0x1000;
    }
    true
}

fn read_timespec(buf: u64) -> Option<(u64, u64)> {
    if !user_range(buf, 16) || !user_mapped(buf, 16) {
        return None;
    }
    unsafe {
        let sec = (buf as *const u64).read_volatile();
        let nsec = ((buf + 8) as *const u64).read_volatile();
        Some((sec, nsec))
    }
}

static VDSO_REPORTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn sys_clock_gettime(clk: u64, buf: u64) -> i64 {
    const EINVAL: i64 = -22;
    let (sec, nsec) = match clk {
        0 | 2 | 5 => {
            let ns = crate::arch::time::realtime_ns();
            (
                (ns / 1_000_000_000u128) as u64,
                (ns % 1_000_000_000u128) as u64,
            )
        }
        1 | 3 | 4 | 6 | 7 => {
            let ns = crate::arch::time::mono_ns();
            (ns / 1_000_000_000, ns % 1_000_000_000)
        }
        _ => return EINVAL,
    };
    if write_timespec(buf, sec, nsec) {
        let calls = crate::arch::vdso::vdso_calls(current_process());
        let ready = crate::arch::vdso::vdso_ready(current_process());
        if (calls > 0 || ready) && !VDSO_REPORTED.swap(true, core::sync::atomic::Ordering::Relaxed)
        {
            log::info!("vdso ok, {} vdsoclock calls", calls);
        }
        0
    } else {
        EFAULT
    }
}

fn sys_gettimeofday(buf: u64, _tz: u64) -> i64 {
    let ns = crate::arch::time::realtime_ns();
    let sec = (ns / 1_000_000_000u128) as u64;
    let usec = (ns % 1_000_000_000u128) as u64 / 1000;
    if !user_range(buf, 16) {
        return EFAULT;
    }
    unsafe {
        (buf as *mut u64).write_volatile(sec);
        ((buf + 8) as *mut u64).write_volatile(usec);
    }
    0
}

fn sys_time(ptr: u64) -> i64 {
    let sec = crate::arch::time::epoch_seconds() as u64;
    if ptr != 0 && (!user_range(ptr, 8) || !user_mapped(ptr, 8)) {
        return EFAULT;
    }
    if ptr != 0 {
        unsafe { (ptr as *mut u64).write_volatile(sec) };
    }
    sec as i64
}

fn sys_nanosleep(req: u64, rem: u64) -> i64 {
    let Some((sec, nsec)) = read_timespec(req) else {
        return EFAULT;
    };
    let duration = sec
        .saturating_mul(1_000_000_000)
        .saturating_add(nsec.min(999_999_999));
    crate::arch::time::nanosleep_ns(duration);
    if rem != 0 && !write_timespec(rem, 0, 0) {
        return EFAULT;
    }
    0
}

fn sys_clock_nanosleep(clk: u64, flags: u64, req: u64, rem: u64) -> i64 {
    const EINVAL: i64 = -22;
    const TIMER_ABSTIME: u64 = 1;
    if clk != 1 && clk != 0 {
        return EINVAL;
    }
    let Some((sec, nsec)) = read_timespec(req) else {
        return EFAULT;
    };
    if flags & TIMER_ABSTIME != 0 {
        let target = sec.saturating_mul(1_000_000_000).saturating_add(nsec);
        if clk == 1 {
            crate::arch::time::wait_until_ns(target);
        } else {
            let now = crate::arch::time::realtime_ns() as u64;
            if target > now {
                crate::arch::time::nanosleep_ns(target - now);
            }
        }
    } else {
        let duration = sec
            .saturating_mul(1_000_000_000)
            .saturating_add(nsec.min(999_999_999));
        crate::arch::time::nanosleep_ns(duration);
    }
    if rem != 0 && !write_timespec(rem, 0, 0) {
        return EFAULT;
    }
    0
}

fn itimerspec_to_ns(buf: u64) -> Option<(u64, u64)> {
    if !user_range(buf, 32) {
        return None;
    }
    unsafe {
        let interval = (buf as *const u64)
            .read_volatile()
            .saturating_mul(1_000_000_000)
            + ((buf + 8) as *const u64).read_volatile();
        let value = ((buf + 16) as *const u64)
            .read_volatile()
            .saturating_mul(1_000_000_000)
            + ((buf + 24) as *const u64).read_volatile();
        Some((interval, value))
    }
}

fn ns_to_itimerspec(buf: u64, interval_ns: u64, value_ns: u64) -> bool {
    if !user_range(buf, 32) {
        return false;
    }
    unsafe {
        (buf as *mut u64).write_volatile(interval_ns / 1_000_000_000);
        ((buf + 8) as *mut u64).write_volatile(interval_ns % 1_000_000_000);
        ((buf + 16) as *mut u64).write_volatile(value_ns / 1_000_000_000);
        ((buf + 24) as *mut u64).write_volatile(value_ns % 1_000_000_000);
    }
    true
}

fn sys_timerfd_create(clockid: u64, _flags: u64) -> i64 {
    if clockid != 0 && clockid != 1 {
        return -22;
    }
    let id = crate::fs::timerfd::create(clockid);
    match process::open_timer(current_process(), id) {
        Some(fd) => fd as i64,
        None => -24,
    }
}

fn sys_timerfd_settime(fd: u64, _flags: u64, new_buf: u64, old_buf: u64) -> i64 {
    let Some(id) = process::timer_handle(current_process(), fd) else {
        return EBADF;
    };
    let Some((interval, value)) = itimerspec_to_ns(new_buf) else {
        return EFAULT;
    };
    let Some((old_interval, old_value)) = crate::fs::timerfd::settime(id, interval, value) else {
        return EBADF;
    };
    if old_buf != 0 && !ns_to_itimerspec(old_buf, old_interval, old_value) {
        return EFAULT;
    }
    0
}

fn sys_timerfd_gettime(fd: u64, cur_buf: u64) -> i64 {
    let Some(id) = process::timer_handle(current_process(), fd) else {
        return EBADF;
    };
    let Some((interval, value)) = crate::fs::timerfd::gettime(id) else {
        return EBADF;
    };
    if ns_to_itimerspec(cur_buf, interval, value) {
        0
    } else {
        EFAULT
    }
}

fn sys_setitimer(which: u64, new_buf: u64, old_buf: u64) -> i64 {
    const EINVAL: i64 = -22;
    if which > 2 {
        return EINVAL;
    }
    let Some((interval, value)) = itimerspec_to_ns(new_buf) else {
        return EFAULT;
    };
    let old = process::getitimer(current_process(), which);
    process::setitimer(current_process(), which, interval, value);
    if old_buf != 0 && !ns_to_itimerspec(old_buf, old.0, old.1) {
        return EFAULT;
    }
    0
}

fn sys_getitimer(which: u64, buf: u64) -> i64 {
    if which > 2 {
        return -22;
    }
    let (interval, value) = process::getitimer(current_process(), which);
    if ns_to_itimerspec(buf, interval, value) {
        0
    } else {
        EFAULT
    }
}

fn sys_epoll_create1(_flags: u64) -> i64 {
    let id = crate::fs::epoll::create();
    match process::open_epoll(current_process(), id) {
        Some(fd) => fd as i64,
        None => -24,
    }
}

fn sys_epoll_ctl(epfd: u64, op: u64, fd: u64, event_ptr: u64) -> i64 {
    let Some(id) = process::epoll_handle(current_process(), epfd) else {
        return EBADF;
    };
    let (events, data) = if op == 1 || op == 2 {
        if !user_range(event_ptr, 16) || !user_mapped(event_ptr, 16) {
            return EFAULT;
        }
        unsafe {
            let events = (event_ptr as *const u32).read_volatile();
            let data = ((event_ptr + 8) as *const u64).read_volatile();
            (events, data)
        }
    } else {
        (0, 0)
    };
    crate::fs::epoll::ctl(id, op, fd, events, data)
}

fn sys_epoll_wait(epfd: u64, events_buf: u64, max: u64, timeout: i64) -> i64 {
    let Some(id) = process::epoll_handle(current_process(), epfd) else {
        return EBADF;
    };
    if !user_range(events_buf, max * 16) || !user_mapped(events_buf, max * 16) {
        return EFAULT;
    }
    crate::fs::epoll::wait(id, current_process(), events_buf, max, timeout)
}

fn sys_poll(fds_ptr: u64, count: u64) -> i64 {
    if count == 0 || count > 65536 {
        return if count > 65536 { -22 } else { 0 };
    }
    if !user_range(fds_ptr, count * 8) {
        return EFAULT;
    }
    let mapper = paging::init(paging::hhdm_offset());
    let me = current_process();
    for index in 0..count as usize {
        let slot = fds_ptr + index as u64 * 8;
        if mapper
            .translate_addr(VirtAddr::new(slot & !0xfff))
            .is_none()
        {
            return EFAULT;
        }
        let fd = unsafe { (slot as *const i32).read_volatile() };
        let valid = (0..8).contains(&fd) && process::fd_open(me, fd as u64);
        if !valid {
            unsafe { ((slot + 4) as *mut u16).write_volatile(0x20) };
        } else {
            unsafe { ((slot + 4) as *mut u16).write_volatile(0) };
        }
    }
    0
}

fn sys_tgkill(_tgid: i64, tid: i64, sig: u64) -> i64 {
    if sig == 0 || sig > 64 {
        return -22;
    }
    if process::post_signal(tid as u64, sig) {
        0
    } else {
        -3
    }
}

fn sys_gettid() -> i64 {
    process::pid_of(current_process()) as i64
}

fn sys_tkill(tid: i64, sig: u64) -> i64 {
    if sig == 0 || sig > 64 {
        return -22;
    }
    if process::post_signal(tid as u64, sig) {
        0
    } else {
        -3
    }
}

fn sys_futex(uaddr: u64, op: u64, val: u64) -> i64 {
    if !user_range(uaddr, 4) {
        return EFAULT;
    }
    let mapper = paging::init(paging::hhdm_offset());
    if mapper
        .translate_addr(VirtAddr::new(uaddr & !0xfff))
        .is_none()
    {
        return EFAULT;
    }
    match op & 0x7F {
        0 => {
            let current = unsafe { (uaddr as *const u32).read_volatile() };
            if current as u64 != val {
                return EAGAIN;
            }
            loop {
                if mapper
                    .translate_addr(VirtAddr::new(uaddr & !0xfff))
                    .is_none()
                {
                    return EFAULT;
                }
                let now = unsafe { (uaddr as *const u32).read_volatile() };
                if now as u64 != val {
                    return 0;
                }
                crate::arch::time::sleep_ticks(1);
            }
        }
        1 => 0,
        _ => -22,
    }
}

fn random_word() -> u64 {
    match x86_64::instructions::random::RdRand::new() {
        Some(generator) => generator.get_u64().unwrap_or_else(fallback_word),
        None => fallback_word(),
    }
}

fn fallback_word() -> u64 {
    crate::arch::time::ticks() ^ 0x9E37_79B9_7F4A_7C15
}

fn sys_getrandom(buf: u64, len: u64) -> i64 {
    if !user_range(buf, len) || !user_mapped(buf, len) {
        return EFAULT;
    }
    let bytes = unsafe { slice::from_raw_parts_mut(buf as *mut u8, len as usize) };
    let mut filled = 0usize;
    while filled + 8 <= bytes.len() {
        let value = random_word();
        bytes[filled..filled + 8].copy_from_slice(&value.to_le_bytes());
        filled += 8;
    }
    while filled < bytes.len() {
        let value = random_word();
        bytes[filled] = value as u8;
        filled += 1;
    }
    len as i64
}

fn sys_rt_sigaction(sig: u64, act: u64, oldact: u64) -> i64 {
    if sig == 0 || sig > 64 {
        return -22;
    }
    if oldact != 0 {
        if !user_range(oldact, 32) {
            return EFAULT;
        }
        let entry = process::sigaction_get(current_process(), sig);
        unsafe {
            (oldact as *mut u64).write_volatile(entry.handler);
            ((oldact + 8) as *mut u64).write_volatile(entry.flags as u64);
            ((oldact + 16) as *mut u64).write_volatile(entry.restorer);
            ((oldact + 24) as *mut u64).write_volatile(entry.mask);
        }
    }
    if act != 0 {
        if !user_range(act, 32) {
            return EFAULT;
        }
        if !user_mapped(act, 32) {
            return EFAULT;
        }
        let handler = unsafe { (act as *const u64).read_volatile() };
        let flags = unsafe { ((act + 8) as *const u64).read_volatile() };
        let restorer = unsafe { ((act + 16) as *const u64).read_volatile() };
        let mask = unsafe { ((act + 24) as *const u64).read_volatile() };
        if flags & 0x0400_0000 == 0 {
            return -22;
        }
        if sig == 9 || sig == 19 {
            return -22;
        }
        process::sigaction_set(
            current_process(),
            sig,
            process::SigEntry {
                handler,
                restorer,
                flags: flags as u32,
                mask,
            },
        );
    }
    0
}

fn sys_rt_sigprocmask(how: u64, set: u64, oldset: u64) -> i64 {
    let me = current_process();
    if oldset != 0 {
        if !user_range(oldset, 8) || !user_mapped(oldset, 8) {
            return EFAULT;
        }
        let blocked = process::sig_mask(me, 3, 0);
        unsafe { (oldset as *mut u64).write_volatile(blocked) };
    }
    if set != 0 {
        if !user_range(set, 8) || !user_mapped(set, 8) {
            return EFAULT;
        }
        let mask = unsafe { (set as *const u64).read_volatile() };
        process::sig_mask(me, how, mask);
    }
    0
}

fn sys_kill(pid: i64, sig: u64) -> i64 {
    if sig > 64 {
        return -22;
    }
    if sig == 0 {
        return 0;
    }
    let me = current_process();
    let targets: alloc::vec::Vec<u64> = if pid > 0 {
        alloc::vec![pid as u64]
    } else if pid == 0 {
        process::group_members(process::pid_of(me), process::pgid_of(me))
    } else {
        process::group_members(process::pid_of(me), (-pid) as u64)
    };
    let mut delivered = false;
    for target in targets {
        if process::post_signal(target, sig) {
            delivered = true;
        }
    }
    if delivered { 0 } else { -3 }
}

fn sys_rt_sigreturn(frame: *mut u64) -> i64 {
    let user_rsp = unsafe { frame.add(17).read() };
    let base = user_rsp.wrapping_sub(8);
    let Some(context) = process::read_user_mem(current_process(), base, 440) else {
        process::exit_process(current_process(), 0);
        task::exit_current(0);
    };
    let mc = 136 + 40;
    let read_reg = |offset: usize| -> u64 {
        let mut value = [0u8; 8];
        value.copy_from_slice(&context[mc + offset..mc + offset + 8]);
        u64::from_le_bytes(value)
    };
    unsafe {
        frame.add(0).write(read_reg(56));
        frame.add(1).write(read_reg(48));
        frame.add(2).write(read_reg(40));
        frame.add(3).write(read_reg(32));
        frame.add(4).write(read_reg(80));
        frame.add(5).write(read_reg(88));
        frame.add(6).write(read_reg(16));
        frame.add(7).write(read_reg(8));
        frame.add(8).write(read_reg(0));
        frame.add(9).write(read_reg(64));
        frame.add(10).write(read_reg(72));
        frame.add(11).write(read_reg(96));
        frame.add(12).write(read_reg(104));
        frame.add(13).write(read_reg(112));
        frame.add(14).write(read_reg(128));
        frame.add(16).write(0x202);
        frame.add(17).write(read_reg(120));
    }
    read_reg(104) as i64
}

const EBADF: i64 = -9;
const EAFNOSUPPORT: i64 = -97;

fn sys_mmap(addr: u64, length: u64, prot: u64, flags: u64, fd: u64, foff: u64) -> i64 {
    let fixed = flags & 0x10 != 0;
    let shared = flags & 0x01 != 0;
    let me = current_process();
    let result = process::mmap(me, addr, length, prot, fixed, shared);
    if result <= 0 {
        return result;
    }
    if fd == 0xffff_ffff_ffff_ffff {
        if length > 0x1000 {
            log::info!("mmap anon len {:#x} -> {:#x}", length, result);
        }
        return result;
    }
    log::info!(
        "mmap fd {} foff {:#x} len {:#x} prot {:#x} -> {:#x}",
        fd,
        foff,
        length,
        prot,
        result
    );
    let source = match process::fd_source(me, fd) {
        Some(source) => source,
        None => return result,
    };
    let base = result as u64;
    let mapper = paging::init(paging::hhdm_offset());
    let mut read = 0u64;
    while read < length {
        let mut chunk = [0u8; 16384];
        let want = ((length - read) as usize).min(16384);
        let got = crate::fs::vfs::read(&source, (foff + read) as usize, &mut chunk[..want], false);
        if got <= 0 {
            break;
        }
        for (index, byte) in chunk[..got as usize].iter().enumerate() {
            let va = base + read + index as u64;
            if let Some(physical) = mapper.translate_addr(VirtAddr::new(va & !0xfff)) {
                let page_base = paging::phys_to_virt(physical).as_u64();
                let target = (page_base + (va & 0xfff)) as *mut u8;
                unsafe { target.write_volatile(*byte) };
            }
        }
        read += got as u64;
    }
    let mut head = [0u8; 4];
    for (index, slot) in head.iter_mut().enumerate() {
        let va = base + index as u64;
        if let Some(physical) = mapper.translate_addr(VirtAddr::new(va & !0xfff)) {
            let page_base = paging::phys_to_virt(physical).as_u64();
            *slot = unsafe { ((page_base + (va & 0xfff)) as *const u8).read_volatile() };
        }
    }
    log::info!("mmap copy head {:02x?}", head);
    result
}

fn sys_munmap(addr: u64, length: u64) -> i64 {
    process::munmap(current_process(), addr, length)
}
const EAGAIN: i64 = -11;

fn user_range(buf: u64, count: u64) -> bool {
    let Some(end) = buf.checked_add(count) else {
        return false;
    };
    if count == 0 {
        return (0x1000..=USER_SPACE_END).contains(&buf) || buf == 0;
    }
    (0x1000..=USER_SPACE_END).contains(&buf) && end <= USER_SPACE_END
}

fn parse_sockaddr(ptr: u64) -> Option<smoltcp::wire::IpEndpoint> {
    if !user_range(ptr, 16) {
        return None;
    }
    unsafe {
        let family = (ptr as *const u16).read_unaligned();
        if family != 2 {
            return None;
        }
        let port = u16::from_be(((ptr + 2) as *const u16).read_unaligned());
        let ip = [
            ((ptr + 4) as *const u8).read(),
            ((ptr + 5) as *const u8).read(),
            ((ptr + 6) as *const u8).read(),
            ((ptr + 7) as *const u8).read(),
        ];
        Some(smoltcp::wire::IpEndpoint::new(
            smoltcp::wire::IpAddress::Ipv4(smoltcp::wire::Ipv4Address::from(ip)),
            port,
        ))
    }
}

fn sys_socket(domain: u64, kind: u64) -> i64 {
    match (domain, kind & 0xff) {
        (2, 2) => {
            let handle = crate::net::add_socket(crate::net::new_udp_socket());
            match process::open_udp(current_process(), handle) {
                Some(fd) => fd as i64,
                None => {
                    crate::net::remove_socket(handle);
                    -24
                }
            }
        }
        (2, 1) => {
            let handle = crate::net::add_tcp_socket(crate::net::new_tcp_socket());
            match process::open_tcp(current_process(), handle) {
                Some(fd) => fd as i64,
                None => {
                    crate::net::remove_socket(handle);
                    -24
                }
            }
        }
        (1, 1) | (1, 2) => {
            let id = crate::fs::unix::create();
            if id == 0 {
                return -24;
            }
            match process::open_unix(current_process(), id) {
                Some(fd) => fd as i64,
                None => -24,
            }
        }
        _ => EAFNOSUPPORT,
    }
}

fn sys_bind(fd: u64, addr: u64, len: u64) -> i64 {
    if len < 8 {
        return -22;
    }
    if let Some(unix_id) = process::unix_handle(current_process(), fd) {
        let Some(path) = parse_sockaddr_un(addr, len) else {
            return -14;
        };
        return if crate::fs::unix::bind(unix_id, &path) {
            0
        } else {
            -98
        };
    }
    let Some(endpoint) = parse_sockaddr(addr) else {
        return -14;
    };
    let listen = smoltcp::wire::IpListenEndpoint {
        addr: if endpoint.addr
            == smoltcp::wire::IpAddress::Ipv4(smoltcp::wire::Ipv4Address::UNSPECIFIED)
        {
            None
        } else {
            Some(endpoint.addr)
        },
        port: endpoint.port,
    };
    let Some(handle) = process::udp_handle(current_process(), fd) else {
        return EBADF;
    };
    let mut net = crate::net::NET.lock();
    let state = net.as_mut().expect("net state");
    let result = match state
        .sockets
        .get_mut::<crate::net::UdpSocket>(handle)
        .bind(listen)
    {
        Ok(()) => 0,
        Err(_) => -22,
    };
    log::debug!("bind fd {} -> {}", fd, result);
    result
}

fn sys_connect(fd: u64, addr: u64, len: u64) -> i64 {
    if len < 8 {
        return -22;
    }
    if let Some(unix_id) = process::unix_handle(current_process(), fd) {
        let Some(path) = parse_sockaddr_un(addr, len) else {
            return -14;
        };
        if crate::fs::unix::connect(unix_id, &path).is_none() {
            return -111;
        }
        loop {
            if crate::fs::unix::connected(unix_id) {
                return 0;
            }
            crate::arch::time::sleep_ticks(1);
            task::schedule();
        }
    }
    let Some(tcp) = process::tcp_handle(current_process(), fd) else {
        return EBADF;
    };
    let Some(endpoint) = parse_sockaddr(addr) else {
        return -14;
    };
    let result = crate::net::with_tcp(tcp, |socket, iface| {
        socket.connect(
            iface.context(),
            endpoint,
            (socket_local_addr(), socket_local_port()),
        )
    });
    match result {
        Some(Ok(())) => loop {
            let state = crate::net::with_tcp_state(tcp, |socket| Some(socket.state()));
            match state {
                Some(TcpState::Established) => return 0,
                Some(TcpState::Closed | TcpState::TimeWait) => {
                    log::info!("tcp connect closed");
                    return -111;
                }
                _ => {}
            }
            crate::arch::time::sleep_ticks(1);
            task::schedule();
        },
        Some(Err(err)) => {
            log::info!("tcp connect err {err:?}");
            -111
        }
        _ => -111,
    }
}

fn parse_sockaddr_un(addr: u64, len: u64) -> Option<String> {
    if !user_range(addr, len.min(110)) || !user_mapped(addr, len.min(110)) || len < 3 {
        return None;
    }
    let family = unsafe { (addr as *const u16).read_volatile() };
    if family != 1 {
        return None;
    }
    let path_bytes =
        unsafe { slice::from_raw_parts((addr + 2) as *const u8, (len as usize - 2).min(108)) };
    let end = path_bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(path_bytes.len());
    let path = core::str::from_utf8(&path_bytes[..end]).ok()?;
    Some(alloc::string::String::from(path))
}

fn socket_local_addr() -> smoltcp::wire::IpAddress {
    smoltcp::wire::IpAddress::Ipv4(smoltcp::wire::Ipv4Address::new(10, 0, 2, 15))
}

static EPHEMERAL_PORT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

fn socket_local_port() -> u16 {
    let offset = EPHEMERAL_PORT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    49152 + (offset % 16384) as u16
}

fn tcp_send(fd: u64, tcp: smoltcp::iface::SocketHandle, buf: u64, count: u64) -> i64 {
    let nonblock = process::file_flags_get(current_process(), fd)
        .map(|f| f & crate::process::O_NONBLOCK != 0)
        .unwrap_or(false);
    let bytes = unsafe { slice::from_raw_parts(buf as *const u8, count as usize) };
    loop {
        let result = crate::net::with_tcp_state(tcp, |socket| {
            if !socket.can_send() {
                return None;
            }
            socket.send_slice(bytes).ok().map(|sent| sent as i64)
        });
        if let Some(sent) = result {
            return sent;
        }
        if nonblock {
            return EAGAIN;
        }
        crate::arch::time::sleep_ticks(1);
        task::schedule();
    }
}

fn tcp_recv(fd: u64, tcp: smoltcp::iface::SocketHandle, buf: u64, count: u64) -> i64 {
    let nonblock = process::file_flags_get(current_process(), fd)
        .map(|f| f & crate::process::O_NONBLOCK != 0)
        .unwrap_or(false);
    let bytes = unsafe { slice::from_raw_parts_mut(buf as *mut u8, count as usize) };
    loop {
        let result = crate::net::with_tcp_state(tcp, |socket| {
            if socket.can_recv() {
                let length = socket.recv_slice(bytes).unwrap_or(0);
                return Some(length as i64);
            }
            match socket.state() {
                TcpState::Closed | TcpState::CloseWait | TcpState::TimeWait => Some(0),
                _ => None,
            }
        });
        if let Some(value) = result {
            return value;
        }
        if nonblock {
            return EAGAIN;
        }
        crate::arch::time::sleep_ticks(1);
        task::schedule();
    }
}

fn sys_sendto(fd: u64, buf: u64, count: u64, addr: u64, addrlen: u64) -> i64 {
    if !user_range(buf, count) {
        return EFAULT;
    }
    if let Some(unix_id) = process::unix_handle(current_process(), fd) {
        let bytes = unsafe { slice::from_raw_parts(buf as *const u8, count as usize) };
        return crate::fs::unix::write(unix_id, bytes) as i64;
    }
    if let Some(tcp) = process::tcp_handle(current_process(), fd) {
        if addr != 0 && addrlen >= 8 {
            return -22;
        }
        return tcp_send(fd, tcp, buf, count);
    }
    if addrlen < 8 {
        return -22;
    }
    let Some(endpoint) = parse_sockaddr(addr) else {
        return -14;
    };
    let Some(handle) = process::udp_handle(current_process(), fd) else {
        return EBADF;
    };
    let bytes = unsafe { slice::from_raw_parts(buf as *const u8, count as usize) };
    let mut net = crate::net::NET.lock();
    let state = net.as_mut().expect("net state");
    let udp = state.sockets.get_mut::<crate::net::UdpSocket>(handle);
    if !udp.can_send() {
        log::debug!("sendto fd {}: EAGAIN", fd);
        return EAGAIN;
    }
    match udp.send_slice(bytes, endpoint) {
        Ok(()) => count as i64,
        Err(_) => -11,
    }
}

fn sys_recvfrom(fd: u64, buf: u64, count: u64, addr: u64, addrlen_ptr: u64) -> i64 {
    if !user_range(buf, count) {
        return EFAULT;
    }
    if let Some(unix_id) = process::unix_handle(current_process(), fd) {
        let bytes = unsafe { slice::from_raw_parts_mut(buf as *mut u8, count as usize) };
        return crate::fs::unix::read(unix_id, 0, bytes, false);
    }
    if let Some(tcp) = process::tcp_handle(current_process(), fd) {
        return tcp_recv(fd, tcp, buf, count);
    }
    let Some(handle) = process::udp_handle(current_process(), fd) else {
        return EBADF;
    };
    let mut net = crate::net::NET.lock();
    let state = net.as_mut().expect("net state");
    let udp = state.sockets.get_mut::<crate::net::UdpSocket>(handle);
    if !udp.can_recv() {
        return EAGAIN;
    }
    let (data, meta) = match udp.recv() {
        Ok(result) => result,
        Err(_) => return EAGAIN,
    };
    let length = data.len().min(count as usize);
    let bytes = unsafe { slice::from_raw_parts_mut(buf as *mut u8, count as usize) };
    bytes[..length].copy_from_slice(&data[..length]);
    if addr != 0 && user_range(addr, 16) && user_mapped(addr, 16) {
        let ip = match meta.endpoint.addr {
            smoltcp::wire::IpAddress::Ipv4(v4) => v4.octets(),
        };
        let record: [u8; 16] = [
            2,
            0,
            (meta.endpoint.port >> 8) as u8,
            (meta.endpoint.port & 0xff) as u8,
            ip[0],
            ip[1],
            ip[2],
            ip[3],
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        unsafe { (addr as *mut u8).copy_from_nonoverlapping(record.as_ptr(), 16) };
        if addrlen_ptr != 0 && user_range(addrlen_ptr, 4) && user_mapped(addrlen_ptr, 4) {
            unsafe { (addrlen_ptr as *mut u32).write_volatile(16) };
        }
    }
    length as i64
}

fn sys_listen(fd: u64, _backlog: u64) -> i64 {
    if process::unix_handle(current_process(), fd).is_some() {
        return 0;
    }
    if process::tcp_handle(current_process(), fd).is_some() {
        return 0;
    }
    EBADF
}

fn sys_shutdown(fd: u64, _how: u64) -> i64 {
    if let Some(_unix_id) = process::unix_handle(current_process(), fd) {
        return 0;
    }
    if let Some(tcp) = process::tcp_handle(current_process(), fd) {
        return match crate::net::with_tcp_state(tcp, |socket| {
            socket.close();
            Some(0i64)
        }) {
            Some(result) => result,
            None => EBADF,
        };
    }
    if process::udp_handle(current_process(), fd).is_some() {
        return 0;
    }
    EBADF
}

fn sys_getsockname(fd: u64, addr: u64, len_ptr: u64) -> i64 {
    if let Some(_unix_id) = process::unix_handle(current_process(), fd) {
        return fill_unix_sockaddr(addr, len_ptr);
    }
    let Some(tcp) = process::tcp_handle(current_process(), fd) else {
        return EBADF;
    };
    let endpoint =
        crate::net::with_tcp_state(tcp, |socket| Some(socket.local_endpoint())).flatten();
    fill_inet_sockaddr(addr, len_ptr, endpoint)
}

fn sys_getpeername(fd: u64, addr: u64, len_ptr: u64) -> i64 {
    let Some(tcp) = process::tcp_handle(current_process(), fd) else {
        return EBADF;
    };
    let endpoint =
        crate::net::with_tcp_state(tcp, |socket| Some(socket.remote_endpoint())).flatten();
    fill_inet_sockaddr(addr, len_ptr, endpoint)
}

fn fill_inet_sockaddr(addr: u64, len_ptr: u64, endpoint: Option<smoltcp::wire::IpEndpoint>) -> i64 {
    let Some(endpoint) = endpoint else {
        return -22;
    };
    if !user_range(addr, 16) || !user_mapped(addr, 16) {
        return EFAULT;
    }
    let ip = match endpoint.addr {
        smoltcp::wire::IpAddress::Ipv4(v4) => v4.octets(),
    };
    let record: [u8; 16] = [
        2,
        0,
        (endpoint.port >> 8) as u8,
        (endpoint.port & 0xff) as u8,
        ip[0],
        ip[1],
        ip[2],
        ip[3],
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    unsafe { (addr as *mut u8).copy_from_nonoverlapping(record.as_ptr(), 16) };
    if len_ptr != 0 && user_range(len_ptr, 4) && user_mapped(len_ptr, 4) {
        unsafe { (len_ptr as *mut u32).write_volatile(16) };
    }
    0
}

fn fill_unix_sockaddr(addr: u64, len_ptr: u64) -> i64 {
    if !user_range(addr, 4) || !user_mapped(addr, 4) {
        return EFAULT;
    }
    let record: [u8; 4] = [1, 0, 0, 0];
    unsafe { (addr as *mut u8).copy_from_nonoverlapping(record.as_ptr(), 4) };
    if len_ptr != 0 && user_range(len_ptr, 4) && user_mapped(len_ptr, 4) {
        unsafe { (len_ptr as *mut u32).write_volatile(4) };
    }
    0
}

fn sys_accept(fd: u64, addr: u64, len_ptr: u64) -> i64 {
    sys_accept4(fd, addr, len_ptr, 0)
}

fn sys_accept4(fd: u64, addr: u64, len_ptr: u64, _flags: u64) -> i64 {
    if let Some(unix_id) = process::unix_handle(current_process(), fd) {
        loop {
            let server_id = crate::fs::unix::accepted_count(unix_id);
            if server_id > 0 {
                let Some(new_fd) = process::open_unix(current_process(), server_id) else {
                    return -24;
                };
                if addr != 0 {
                    fill_unix_sockaddr(addr, len_ptr);
                }
                return new_fd as i64;
            }
            crate::arch::time::sleep_ticks(1);
            task::schedule();
        }
    }
    let Some(tcp) = process::tcp_handle(current_process(), fd) else {
        return EBADF;
    };
    loop {
        let established =
            crate::net::with_tcp_state(tcp, |socket| Some(socket.state() == TcpState::Established))
                .unwrap_or(false);
        if established {
            let remote =
                crate::net::with_tcp_state(tcp, |socket| Some(socket.remote_endpoint())).flatten();
            let old_handle = process::tcp_handle(current_process(), fd);
            let new_fd = process::dup_fd(current_process(), fd);
            if let Some(new_fd) = new_fd {
                let fresh = crate::net::add_tcp_socket(crate::net::new_tcp_socket());
                let _ = crate::net::with_tcp_state(fresh, |socket| {
                    socket
                        .listen(smoltcp::wire::IpListenEndpoint {
                            addr: None,
                            port: 12345,
                        })
                        .ok()
                });
                if let Some(old_handle) = old_handle {
                    crate::net::swap_socket(fd, old_handle, fresh);
                }
                if addr != 0 {
                    fill_inet_sockaddr(addr, len_ptr, remote);
                }
                return new_fd as i64;
            }
            return -24;
        }
        crate::arch::time::sleep_ticks(1);
        task::schedule();
    }
}

fn sys_sendmsg(fd: u64, msghdr: u64) -> i64 {
    if !user_range(msghdr, 56) || !user_mapped(msghdr, 56) {
        return EFAULT;
    }
    let iov_base = unsafe { ((msghdr + 16) as *const u64).read_volatile() };
    let iov_len = unsafe { ((msghdr + 24) as *const u64).read_volatile() };
    let control = unsafe { ((msghdr + 32) as *const u64).read_volatile() };
    let control_len = unsafe { ((msghdr + 40) as *const u64).read_volatile() };
    if !user_range(iov_base, iov_len) || !user_mapped(iov_base, iov_len) {
        return EFAULT;
    }
    let bytes = unsafe { slice::from_raw_parts(iov_base as *const u8, iov_len as usize) };
    if let Some(unix_id) = process::unix_handle(current_process(), fd) {
        let written = crate::fs::unix::write(unix_id, bytes);
        if control != 0
            && control_len >= 16
            && user_range(control, control_len)
            && user_mapped(control, control_len)
        {
            let payload_len = (control_len as usize).saturating_sub(16);
            let mut fds = Vec::new();
            for index in 0..(payload_len / 4) {
                let value =
                    unsafe { ((control + 16 + index as u64 * 4) as *const u32).read_volatile() };
                fds.push((current_process(), value));
            }
            if !fds.is_empty() {
                crate::fs::unix::push_fds(unix_id, fds);
            }
        }
        return written as i64;
    }
    EBADF
}

fn sys_recvmsg(fd: u64, msghdr: u64) -> i64 {
    if !user_range(msghdr, 56) || !user_mapped(msghdr, 56) {
        return EFAULT;
    }
    let iov_base = unsafe { ((msghdr + 16) as *const u64).read_volatile() };
    let iov_len = unsafe { ((msghdr + 24) as *const u64).read_volatile() };
    let control = unsafe { ((msghdr + 32) as *const u64).read_volatile() };
    let control_len = unsafe { ((msghdr + 40) as *const u64).read_volatile() };
    if !user_range(iov_base, iov_len) || !user_mapped(iov_base, iov_len) {
        return EFAULT;
    }
    let bytes = unsafe { slice::from_raw_parts_mut(iov_base as *mut u8, iov_len as usize) };
    if let Some(unix_id) = process::unix_handle(current_process(), fd) {
        let count = crate::fs::unix::read(unix_id, 0, bytes, false);
        if control != 0
            && control_len >= 16
            && user_range(control, control_len)
            && user_mapped(control, control_len)
        {
            let fds = crate::fs::unix::pop_fds(unix_id);
            let mut records: Vec<u8> = Vec::new();
            for (sender, source_fd) in &fds {
                let Some(source) = process::fd_source_of(*sender, *source_fd as u64) else {
                    continue;
                };
                let Some(new_fd) = process::dup_source_into(current_process(), &source) else {
                    continue;
                };
                records.extend_from_slice(&(new_fd as u32).to_le_bytes());
            }
            if !records.is_empty() {
                let total = (16 + records.len()) as u64;
                unsafe {
                    (control as *mut u64).write_volatile(total);
                    ((control + 8) as *mut u32).write_volatile(1);
                    ((control + 12) as *mut u32).write_volatile(1);
                    core::ptr::copy_nonoverlapping(
                        records.as_ptr(),
                        (control + 16) as *mut u8,
                        records.len(),
                    );
                    if user_range(msghdr + 48, 8) {
                        ((msghdr + 48) as *mut u64).write_volatile(total);
                    }
                }
            }
        }
        return count;
    }
    EBADF
}

fn sys_getpid() -> i64 {
    process::pid_of(current_process()) as i64
}

fn sys_exit(code: u64) -> i64 {
    if task::current_is_thread() {
        task::thread_exit_current();
    }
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

fn sys_execve(frame: *mut u64, path_ptr: u64, argv_ptr: u64, envp_ptr: u64) -> i64 {
    const ENOEXEC: i64 = -8;
    let raw_path = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let path = match vfs_resolve(&process::cwd_of(current_process()), raw_path) {
        Some(path) => path,
        None => return -2,
    };
    let Some(source) = crate::fs::vfs::open(&path, false) else {
        return -2;
    };
    let bytes = match read_image_source(&source) {
        Some(bytes) => bytes,
        None => return ENOEXEC,
    };
    let args = match read_user_args(argv_ptr) {
        Ok(args) => args,
        Err(errno) => return errno,
    };
    let env = match read_user_args(envp_ptr) {
        Ok(env) => env,
        Err(errno) => return errno,
    };
    let mut cmdline = alloc::vec::Vec::new();
    for arg in &args {
        cmdline.extend_from_slice(arg);
        cmdline.push(0);
    }
    let me = current_process();
    process::prepare_exec(me);
    let Some(info) = crate::user::load(&bytes, me) else {
        return ENOEXEC;
    };
    let mut entry = info.entry;
    let mut auxv: alloc::vec::Vec<(u64, u64)> = alloc::vec![
        (3, info.phdr),
        (4, 56),
        (5, info.phnum),
        (6, 4096),
        (9, info.entry),
        (11, 0),
        (12, 0),
        (13, 0),
        (14, 0),
        (16, 0),
        (17, 100),
        (23, 0),
    ];
    if let Some(vdso_base) = crate::arch::vdso::map_vdso(me) {
        auxv.push((33, vdso_base));
    }
    if let Some(interp_path) = info.interp.clone() {
        let Some(interp_bytes) = read_image_file(&interp_path) else {
            return ENOEXEC;
        };
        let Some(interp_info) = crate::user::load_interp(&interp_bytes, me) else {
            return ENOEXEC;
        };
        auxv.insert(0, (7, interp_info.base));
        entry = interp_info.entry;
        log::info!(
            "interp {} loaded at {:#x} entry {:#x}",
            interp_path,
            interp_info.base,
            interp_info.entry
        );
    }
    process::reset_fs_base(me);
    task::task_set_fs_base(me, 0);
    if info.phdr == 0 {
        auxv.retain(|(key, _)| *key != 3 && *key != 4 && *key != 5);
    }
    let Some(new_rsp) = process::write_exec_stack(me, &args, &env, &auxv, path.as_bytes()) else {
        return ENOEXEC;
    };
    process::set_exec_info(me, &path, &cmdline);
    unsafe {
        frame.add(12).write(0);
        frame.add(14).write(entry);
        frame.add(17).write(new_rsp);
    }
    0
}

fn read_image_source(source: &crate::fs::vfs::FileSource) -> Option<alloc::vec::Vec<u8>> {
    let total = crate::fs::vfs::size(source)?;
    let mut bytes = alloc::vec::Vec::new();
    let mut offset = 0u64;
    while offset < total {
        let chunk_start = offset as usize;
        bytes.resize(chunk_start + 16384, 0);
        let slice = &mut bytes[chunk_start..];
        let count = crate::fs::vfs::read(source, offset as usize, slice, false);
        if count == 0 {
            bytes.truncate(chunk_start);
            break;
        }
        bytes.truncate(chunk_start + count as usize);
        offset += count as u64;
    }
    if bytes.is_empty() { None } else { Some(bytes) }
}

fn read_image_file(path: &str) -> Option<alloc::vec::Vec<u8>> {
    let mut source = crate::fs::vfs::open(path, false);
    if source.is_none() {
        source = crate::fs::vfs::open(&alloc::format!("/ext4{}", path), false);
    }
    let source = source?;
    read_image_source(&source)
}

fn read_user_args(argv_ptr: u64) -> Result<alloc::vec::Vec<alloc::vec::Vec<u8>>, i64> {
    if argv_ptr == 0 {
        return Ok(alloc::vec::Vec::new());
    }
    let mut args = alloc::vec::Vec::new();
    let mut index = 0u64;
    loop {
        let slot = argv_ptr + index * 8;
        if !user_range(slot, 8) || !user_mapped(slot, 8) {
            return Err(EFAULT);
        }
        let pointer = unsafe { (slot as *const u64).read_volatile() };
        if pointer == 0 {
            break;
        }
        let mut arg = alloc::vec::Vec::new();
        let mut cursor = pointer;
        while cursor < pointer + 256 {
            if !user_range(cursor, 1) {
                return Err(EFAULT);
            }
            let byte = unsafe { (cursor as *const u8).read_volatile() };
            if byte == 0 {
                break;
            }
            arg.push(byte);
            cursor += 1;
        }
        args.push(arg);
        index += 1;
    }
    Ok(args)
}

fn sys_wait4(pid: i64, status_ptr: u64) -> i64 {
    let me = current_process();
    loop {
        if process::signal_exit_requested(me) {
            process::exit_process(me, 0);
            task::exit_current(0);
        }
        if let Some((child_pid, status)) = process::reap_child(me, pid) {
            log::info!("reap pid {} status {:#x}", child_pid, status);
            if status_ptr != 0 && !user_mapped(status_ptr, 4) {
                return EFAULT;
            }
            if status_ptr != 0 {
                unsafe { (status_ptr as *mut u32).write_volatile(status) };
            }
            return child_pid as i64;
        }
        if !process::has_children(me, pid) {
            log::info!("wait echild {}", pid);
            return -10;
        }
        crate::arch::time::sleep_ticks(1);
    }
}

fn sys_pipe(fds_ptr: u64) -> i64 {
    if !user_range(fds_ptr, 8) {
        return EFAULT;
    }
    let Some((read_fd, write_fd)) = process::pipefds(current_process(), crate::fs::pipe::create())
    else {
        return -24;
    };
    unsafe {
        (fds_ptr as *mut u32).write_volatile(read_fd as u32);
        ((fds_ptr + 4) as *mut u32).write_volatile(write_fd as u32);
    }
    0
}

fn sys_dup(fd: u64) -> i64 {
    match process::dup_fd(current_process(), fd) {
        Some(new_fd) => new_fd as i64,
        None => -9,
    }
}

fn sys_dup2(fd: u64, new_fd: u64) -> i64 {
    match process::dup2_fd(current_process(), fd, new_fd) {
        Some(new_fd) => new_fd as i64,
        None => -9,
    }
}

fn sys_sendfile(out_fd: u64, in_fd: u64, offset_ptr: u64, count: u64) -> i64 {
    if count == 0 {
        return 0;
    }
    let count = count.min(1 << 20) as usize;
    let me = current_process();
    let Some(in_source) = process::fd_source(me, in_fd) else {
        return -9;
    };
    let mut out_source = match process::fd_source(me, out_fd) {
        Some(source) => source,
        None => return -9,
    };
    let mut offset: u64 = if offset_ptr != 0 {
        if !user_range(offset_ptr, 8) {
            return EFAULT;
        }
        unsafe { (offset_ptr as *const u64).read_volatile() }
    } else {
        match process::fd_offset(me, in_fd) {
            Some(offset) => offset,
            None => return -9,
        }
    };
    let mut chunk = [0u8; 512];
    let mut transferred: i64 = 0;
    while transferred < count as i64 {
        let want = ((count as u64 - transferred as u64) as usize).min(512);
        let read_count =
            crate::fs::vfs::read(&in_source, offset as usize, &mut chunk[..want], false);
        if read_count <= 0 {
            break;
        }
        let write_count =
            crate::fs::vfs::write(&mut out_source, 0, &chunk[..read_count as usize], false);
        if write_count != read_count as usize {
            break;
        }
        offset += read_count as u64;
        transferred += read_count;
    }
    if offset_ptr != 0 && user_range(offset_ptr, 8) {
        unsafe { (offset_ptr as *mut u64).write_volatile(offset) };
    }
    transferred
}

fn sys_setpgid(pid: i64, pgid: i64) -> i64 {
    process::setpgid(current_process(), pid, pgid)
}

fn sys_getpgid(pid: i64) -> i64 {
    process::getpgid(current_process(), pid)
}

fn sys_setsid() -> i64 {
    process::setsid(current_process())
}

fn sys_getsid(pid: i64) -> i64 {
    process::getsid(current_process(), pid)
}

fn sys_open(path: u64, flags: u64) -> i64 {
    let name = match read_user_str(path) {
        Ok(name) => name,
        Err(errno) => return errno,
    };
    let me = current_process();
    let resolved = match vfs_resolve(&process::cwd_of(me), name) {
        Some(resolved) => resolved,
        None => return -22,
    };
    match process::open(me, &resolved, flags as u32) {
        Some(fd) => fd as i64,
        None => -2,
    }
}

fn vfs_resolve(cwd: &str, path: &str) -> Option<alloc::string::String> {
    crate::fs::vfs::resolve(cwd, path)
}

fn resolve_at(dirfd: i64, path: &str) -> Option<alloc::string::String> {
    const AT_FDCWD: i64 = -100;
    let me = current_process();
    if dirfd == AT_FDCWD || path.starts_with('/') {
        return vfs_resolve(&process::cwd_of(me), path);
    }
    let source = process::fd_source(me, dirfd as u64)?;
    match source {
        crate::fs::vfs::FileSource::Dir(dir) => {
            let stripped = dir.strip_prefix('/').unwrap_or(&dir);
            if path.starts_with('/') {
                Some(alloc::string::String::from(path))
            } else if stripped.is_empty() {
                Some(alloc::format!("/{}", path))
            } else {
                Some(alloc::format!("/{}/{}", stripped, path))
            }
        }
        _ => None,
    }
}

fn sys_openat(dirfd: u64, path_ptr: u64, flags: u64) -> i64 {
    let path = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let resolved = match resolve_at(dirfd as i64, path) {
        Some(resolved) => resolved,
        None => return -9,
    };
    match process::open(current_process(), &resolved, flags as u32) {
        Some(fd) => fd as i64,
        None => -2,
    }
}

fn sys_getcwd(buf: u64, size: u64) -> i64 {
    if !user_range(buf, size) {
        return EFAULT;
    }
    let cwd = process::cwd_of(current_process());
    let full = if cwd.is_empty() {
        alloc::string::String::from("/")
    } else {
        alloc::format!("/{}", cwd)
    };
    let bytes = full.as_bytes();
    if bytes.len() as u64 + 1 > size {
        return -34;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, bytes.len());
        ((buf + bytes.len() as u64) as *mut u8).write_volatile(0);
    }
    bytes.len() as i64 + 1
}

fn sys_chdir(path_ptr: u64) -> i64 {
    let path = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let me = current_process();
    let resolved = match vfs_resolve(&process::cwd_of(me), path) {
        Some(resolved) => resolved,
        None => return -2,
    };
    if !crate::fs::vfs::is_dir(&resolved) {
        return -20;
    }
    let stripped = alloc::string::String::from(resolved.strip_prefix('/').unwrap_or(&resolved));
    process::set_cwd(me, stripped);
    0
}

fn fill_statx(buf: u64, info: crate::fs::vfs::StatInfo) -> i64 {
    if !user_range(buf, 256) {
        return EFAULT;
    }
    unsafe {
        (buf as *mut u32).write_volatile(0x7FF);
        ((buf + 4) as *mut u32).write_volatile(1024);
        ((buf + 8) as *mut u64).write_volatile(0);
        ((buf + 16) as *mut u32).write_volatile(info.nlink);
        ((buf + 20) as *mut u32).write_volatile(0);
        ((buf + 24) as *mut u32).write_volatile(0);
        ((buf + 28) as *mut u16).write_volatile(info.mode);
        ((buf + 32) as *mut u64).write_volatile(info.ino);
        ((buf + 40) as *mut u64).write_volatile(info.size);
        ((buf + 48) as *mut u64).write_volatile(info.size.div_ceil(512));
        ((buf + 56) as *mut u64).write_volatile(0x7FF);
        for base in [64u64, 80, 96, 112] {
            ((buf + base) as *mut u64).write_volatile(0);
            ((buf + base + 8) as *mut u32).write_volatile(0);
        }
    }
    0
}

fn stat_path(dirfd: u64, path_ptr: u64, flags: u64, buf: u64) -> i64 {
    const AT_EMPTY_PATH: u64 = 0x1000;
    let me = current_process();
    if flags & AT_EMPTY_PATH != 0 && (path_ptr == 0 || !user_range(path_ptr, 1)) {
        let Some(source) = process::fd_source(me, dirfd) else {
            return EBADF;
        };
        return match crate::fs::vfs::stat_source(&source) {
            Some(info) => fill_statx(buf, info),
            None => -9,
        };
    }
    let path = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let resolved = match resolve_at(dirfd as i64, path) {
        Some(resolved) => resolved,
        None => return -9,
    };
    match crate::fs::vfs::stat(&resolved) {
        Some(info) => fill_stat_kernel(buf, info),
        None => -2,
    }
}

fn sys_statx(dirfd: u64, path_ptr: u64, flags: u64, _mask: u64, buf: u64) -> i64 {
    const AT_EMPTY_PATH: u64 = 0x1000;
    let me = current_process();
    if flags & AT_EMPTY_PATH != 0 {
        let Some(source) = process::fd_source(me, dirfd) else {
            return EBADF;
        };
        return match crate::fs::vfs::stat_source(&source) {
            Some(info) => fill_statx(buf, info),
            None => -9,
        };
    }
    let path = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let resolved = match resolve_at(dirfd as i64, path) {
        Some(resolved) => resolved,
        None => return -9,
    };
    match crate::fs::vfs::stat(&resolved) {
        Some(info) => fill_statx(buf, info),
        None => -2,
    }
}

fn fill_stat_kernel(buf: u64, info: crate::fs::vfs::StatInfo) -> i64 {
    if !user_range(buf, 144) {
        return EFAULT;
    }
    unsafe {
        (buf as *mut u64).write_volatile(1);
        ((buf + 8) as *mut u64).write_volatile(info.ino);
        ((buf + 16) as *mut u64).write_volatile(info.nlink as u64);
        ((buf + 24) as *mut u32).write_volatile(info.mode as u32);
        ((buf + 28) as *mut u32).write_volatile(0);
        ((buf + 32) as *mut u32).write_volatile(0);
        ((buf + 36) as *mut u32).write_volatile(0);
        ((buf + 40) as *mut u64).write_volatile(0);
        ((buf + 48) as *mut u64).write_volatile(info.size);
        ((buf + 56) as *mut u64).write_volatile(1024);
        ((buf + 64) as *mut u64).write_volatile(info.size.div_ceil(512));
        for base in [72u64, 88, 104] {
            ((buf + base) as *mut u64).write_volatile(0);
            ((buf + base + 8) as *mut u64).write_volatile(0);
        }
    }
    0
}

fn sys_fstat(fd: u64, buf: u64) -> i64 {
    let me = current_process();
    let Some(source) = process::fd_source(me, fd) else {
        return EBADF;
    };
    match crate::fs::vfs::stat_source(&source) {
        Some(info) => fill_stat_kernel(buf, info),
        None => -9,
    }
}

fn sys_stat(path_ptr: u64, buf: u64) -> i64 {
    const AT_FDCWD: u64 = (-100i64) as u64;
    stat_path(AT_FDCWD, path_ptr, 0, buf)
}

fn sys_newfstatat(dirfd: u64, path_ptr: u64, buf: u64, flags: u64) -> i64 {
    stat_path(dirfd, path_ptr, flags, buf)
}

fn sys_lseek(fd: u64, offset: i64, whence: u64) -> i64 {
    const ESPIPE: i64 = -29;
    let me = current_process();
    let source = match process::fd_source(me, fd) {
        Some(source) => source,
        None => return EBADF,
    };
    if vfs_size(&source).is_none() {
        return ESPIPE;
    }
    let cur = process::fd_offset(me, fd).unwrap_or(0);
    let target: i64 = match whence {
        0 => offset,
        1 => cur as i64 + offset,
        2 => {
            let size = vfs_size(&source).unwrap_or(0) as i64;
            size + offset
        }
        _ => return -22,
    };
    if target < 0 {
        return -22;
    }
    if process::fd_seek(me, fd, target as u64).is_none() {
        return EBADF;
    }
    target
}

fn vfs_size(source: &crate::fs::vfs::FileSource) -> Option<u64> {
    crate::fs::vfs::size(source)
}

fn sys_pread(fd: u64, buf: u64, count: u64, offset: u64) -> i64 {
    if !user_range(buf, count) {
        return EFAULT;
    }
    let me = current_process();
    let Some(source) = process::fd_source(me, fd) else {
        return EBADF;
    };
    let bytes = unsafe { slice::from_raw_parts_mut(buf as *mut u8, count as usize) };
    crate::fs::vfs::read(&source, offset as usize, bytes, false)
}

fn sys_pwrite(fd: u64, buf: u64, count: u64, offset: u64) -> i64 {
    if !user_range(buf, count) {
        return EFAULT;
    }
    let me = current_process();
    let Some(source) = process::fd_source(me, fd) else {
        return EBADF;
    };
    let bytes = unsafe { slice::from_raw_parts(buf as *const u8, count as usize) };
    crate::fs::vfs::write(&mut { source }, offset as usize, bytes, false) as i64
}

fn sys_readv(fd: u64, iov_ptr: u64, iovcnt: u64) -> i64 {
    if iovcnt == 0 || iovcnt > 1024 {
        return -22;
    }
    let me = current_process();
    let source = match process::fd_source(me, fd) {
        Some(source) => source,
        None => return EBADF,
    };
    let mut offset = process::fd_offset(me, fd).unwrap_or(0);
    let mut total = 0i64;
    for index in 0..iovcnt {
        let entry = iov_ptr + index * 16;
        if !user_range(entry, 16) {
            return total.max(EFAULT);
        }
        let base = unsafe { (entry as *const u64).read_volatile() };
        let len = unsafe { ((entry + 8) as *const u64).read_volatile() };
        if len == 0 {
            continue;
        }
        if !user_range(base, len) {
            return total.max(EFAULT);
        }
        let want = len as usize;
        let mut chunk = alloc::vec![0u8; want];
        let got = crate::fs::vfs::read(&source, offset as usize, &mut chunk, false);
        if got > 0 {
            let got = got as usize;
            unsafe {
                (base as *mut u8).copy_from_nonoverlapping(chunk.as_ptr(), got);
            }
            offset += got as u64;
            total += got as i64;
        }
        if got < want as i64 {
            break;
        }
    }
    let _ = process::fd_seek(me, fd, offset);
    total
}

fn sys_writev(fd: u64, iov_ptr: u64, iovcnt: u64) -> i64 {
    if iovcnt == 0 || iovcnt > 1024 {
        return -22;
    }
    let me = current_process();
    let mut source = match process::fd_source(me, fd) {
        Some(source) => source,
        None => return EBADF,
    };
    let mut offset = process::fd_offset(me, fd).unwrap_or(0);
    let mut total = 0i64;
    for index in 0..iovcnt {
        let entry = iov_ptr + index * 16;
        if !user_range(entry, 16) {
            return total.max(EFAULT);
        }
        let base = unsafe { (entry as *const u64).read_volatile() };
        let len = unsafe { ((entry + 8) as *const u64).read_volatile() };
        if len == 0 {
            continue;
        }
        if !user_range(base, len) {
            return total.max(EFAULT);
        }
        let bytes = unsafe { slice::from_raw_parts(base as *const u8, len as usize) };
        let written = crate::fs::vfs::write(&mut source, offset as usize, bytes, false);
        offset += written as u64;
        total += written as i64;
        if (written as u64) < len {
            break;
        }
    }
    let _ = process::fd_seek(me, fd, offset);
    total
}

fn sys_fcntl(fd: u64, cmd: u64, arg: u64) -> i64 {
    let me = current_process();
    match cmd {
        0 | 1030 => match process::dup_fd_from(me, fd, arg, cmd == 1030) {
            Some(new_fd) => new_fd as i64,
            None => EBADF,
        },
        1 => process::fd_flags_get(me, fd).map_or(EBADF, |flags| flags as i64),
        2 => {
            if process::fd_flags_set(me, fd, arg as u32) {
                0
            } else {
                EBADF
            }
        }
        3 => process::file_flags_get(me, fd).map_or(EBADF, |flags| flags as i64),
        4 => {
            if process::file_flags_set(me, fd, arg as u32) {
                0
            } else {
                EBADF
            }
        }
        _ => -22,
    }
}

fn sys_ioctl(fd: u64, cmd: u64, arg: u64) -> i64 {
    const ENOTTY: i64 = -25;
    let me = current_process();
    let Some(source) = process::fd_source(me, fd) else {
        return EBADF;
    };
    let is_tty = matches!(source, crate::fs::vfs::FileSource::Tty);
    match cmd {
        0x5401 => {
            if !is_tty || !user_range(arg, 36) {
                return ENOTTY;
            }
            unsafe {
                core::ptr::write_bytes(arg as *mut u8, 0, 36);
            }
            0
        }
        0x5413 => {
            if !is_tty || !user_range(arg, 8) {
                return ENOTTY;
            }
            unsafe {
                (arg as *mut u16).write_volatile(24);
                ((arg + 2) as *mut u16).write_volatile(80);
                ((arg + 4) as *mut u16).write_volatile(0);
                ((arg + 6) as *mut u16).write_volatile(0);
            }
            0
        }
        _ => ENOTTY,
    }
}

fn sys_dup3(fd: u64, new_fd: u64, flags: u64) -> i64 {
    if flags & !0x80000 != 0 || fd == new_fd {
        return -22;
    }
    match process::dup2_fd_flags(current_process(), fd, new_fd, flags as u32) {
        Some(result) => result as i64,
        None => EBADF,
    }
}

#[allow(dead_code)]
fn sys_pipe2(fds_ptr: u64, flags: u64) -> i64 {
    if flags & !0x800 != 0 {
        return -22;
    }
    if !user_range(fds_ptr, 8) {
        return EFAULT;
    }
    let Some((read_fd, write_fd)) = process::pipefds(current_process(), crate::fs::pipe::create())
    else {
        return -24;
    };
    if flags & 0x800 != 0 {
        let _ = process::file_flags_add(current_process(), read_fd, 0x800);
    }
    unsafe {
        (fds_ptr as *mut u32).write_volatile(read_fd as u32);
        ((fds_ptr + 4) as *mut u32).write_volatile(write_fd as u32);
    }
    0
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
        let cursor = path + length as u64;
        if cursor & 0xfff == 0
            && cursor != path
            && mapper.translate_addr(VirtAddr::new(cursor)).is_none()
        {
            return Err(EFAULT);
        }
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
