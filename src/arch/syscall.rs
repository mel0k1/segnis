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
    a4: u64,
    a5: u64,
    a6: u64,
) -> i64 {
    match sysno {
        1 => sys_write(a1, a2, a3),
        2 => sys_open(a1, a2),
        0 => sys_read(a1, a2, a3),
        3 => sys_close(a1),
        12 => sys_brk(a1),
        39 => sys_getpid(),
        9 => sys_mmap(a1, a2, a3, a4),
        11 => sys_munmap(a1, a2),
        41 => sys_socket(a1, a2),
        44 => sys_sendto(a1, a2, a3, a5, a6),
        45 => sys_recvfrom(a1, a2, a3, a5, a6),

        49 => sys_bind(a1, a2, a3),
        22 => sys_pipe(a1),
        32 => sys_dup(a1),
        33 => sys_dup2(a1, a2),
        40 => sys_sendfile(a1, a2, a3, a4),
        109 => sys_setpgid(a1 as i64, a2 as i64),
        113 => sys_setsid(),
        132 => sys_getpgid(a1 as i64),
        147 => sys_getsid(a1 as i64),
        57 => sys_fork(frame),
        59 => sys_execve(frame, a1, a2, a3),
        60 => sys_exit(a1),
        61 => sys_wait4(a1 as i64, a2),
        _ => ENOSYS,
    }
}

const EBADF: i64 = -9;
const EAFNOSUPPORT: i64 = -97;

fn sys_mmap(addr: u64, length: u64, prot: u64, _flags: u64) -> i64 {
    if addr != 0 {
        return -22;
    }
    process::mmap(current_process(), addr, length, prot)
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
    if domain != 2 || kind != 2 {
        return EAFNOSUPPORT;
    }
    let handle = crate::net::add_socket(crate::net::new_udp_socket());
    let result = match process::open_udp(current_process(), handle) {
        Some(fd) => fd as i64,
        None => {
            crate::net::remove_socket(handle);
            -24
        }
    };
    log::debug!("socket -> {}", result);
    result
}

fn sys_bind(fd: u64, addr: u64, len: u64) -> i64 {
    if len < 8 {
        return -22;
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

fn sys_sendto(fd: u64, buf: u64, count: u64, addr: u64, addrlen: u64) -> i64 {
    if !user_range(buf, count) {
        return EFAULT;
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
    if addr != 0 && user_range(addr, 16) {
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
        if addrlen_ptr != 0 && user_range(addrlen_ptr, 4) {
            unsafe { (addrlen_ptr as *mut u32).write_volatile(16) };
        }
    }
    length as i64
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

fn sys_execve(frame: *mut u64, path_ptr: u64, argv_ptr: u64, _envp: u64) -> i64 {
    const ENOEXEC: i64 = -8;
    let path = match read_user_str(path_ptr) {
        Ok(path) => path,
        Err(errno) => return errno,
    };
    let Some(source) = crate::fs::vfs::open(path, false) else {
        return -2;
    };
    let mut bytes = alloc::vec::Vec::new();
    match &source {
        crate::fs::vfs::FileSource::Initfs(index) => {
            bytes.extend_from_slice(crate::fs::initfs::data(*index));
        }
        crate::fs::vfs::FileSource::Fat {
            cluster,
            size,
            dir_lba,
            dir_slot,
        } => {
            let file = crate::fs::fat::File {
                cluster: *cluster,
                size: *size,
                dir_lba: *dir_lba,
                dir_slot: *dir_slot,
            };
            let mut offset = 0usize;
            loop {
                let mut chunk = [0u8; 512];
                let count = crate::fs::fat::read(&file, offset, &mut chunk);
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..count]);
                offset += count;
            }
        }
        crate::fs::vfs::FileSource::Ext4(path) => {
            let mut offset = 0u64;
            loop {
                let mut chunk = [0u8; 512];
                let count = crate::fs::ext4::read(path, offset, &mut chunk);
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..count]);
                offset += count as u64;
            }
        }
        _ => return ENOEXEC,
    }
    if bytes.is_empty() {
        return ENOEXEC;
    }
    let args = match read_user_args(argv_ptr) {
        Ok(args) => args,
        Err(errno) => return errno,
    };
    let me = current_process();
    process::prepare_exec(me);
    let Some((entry, _stack_top)) = crate::user::load(&bytes, me) else {
        return ENOEXEC;
    };
    let Some(new_rsp) = process::write_exec_stack(me, &args) else {
        return ENOEXEC;
    };
    unsafe {
        frame.add(12).write(0);
        frame.add(14).write(entry);
        frame.add(17).write(new_rsp);
    }
    0
}

fn read_user_args(argv_ptr: u64) -> Result<alloc::vec::Vec<alloc::vec::Vec<u8>>, i64> {
    if argv_ptr == 0 {
        return Ok(alloc::vec::Vec::new());
    }
    let mut args = alloc::vec::Vec::new();
    let mut index = 0u64;
    loop {
        let slot = argv_ptr + index * 8;
        if !user_range(slot, 8) {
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
        if let Some((child_pid, code)) = process::reap_child(me, pid) {
            if status_ptr != 0 {
                let status = code << 8;
                unsafe { (status_ptr as *mut u32).write_volatile(status) };
            }
            return child_pid as i64;
        }
        if !process::has_children(me, pid) {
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
        let read_count = crate::fs::vfs::read(&in_source, offset as usize, &mut chunk[..want]);
        if read_count <= 0 {
            break;
        }
        let write_count = crate::fs::vfs::write(&mut out_source, 0, &chunk[..read_count as usize]);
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
    let create = flags & 0x40 != 0;
    match process::open(current_process(), name, create) {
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
