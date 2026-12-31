use alloc::vec::Vec;
use core::cell::UnsafeCell;

use log::info;
use spin::Mutex;
use x86_64::instructions::interrupts;
use x86_64::structures::paging::{
    Mapper, OffsetPageTable, PageTableFlags, PhysFrame, Size4KiB, Translate,
};

use x86_64::VirtAddr;

use crate::fs::vfs;
use crate::mem::aspace::AddressSpace;
use crate::mem::{frame, paging};
use crate::task::ForkFrame;
use x86_64::structures::paging::PageTable;
use x86_64::structures::paging::page_table::PageTableEntry;

const MAX_PROCESSES: usize = 16;
const MAX_FDS: usize = 8;
pub const KERNEL_PROCESS: usize = 0;
pub const HEAP_BASE: u64 = 0x5000_0000;
pub const HEAP_LIMIT: u64 = 0x5800_0000;
pub const MMAP_BASE: u64 = 0x6000_0000;
pub const MMAP_LIMIT: u64 = 0x6800_0000;

#[derive(Clone, Copy)]
pub struct Vma {
    pub start: u64,
    pub end: u64,
    pub writable: bool,
    pub executable: bool,
}

const EBADF: i64 = -9;

#[derive(Clone)]
pub struct OpenFile {
    source: vfs::FileSource,
    offset: usize,
}

pub struct Process {
    pid: u64,
    parent: u64,
    pgid: u64,
    sid: u64,
    space: AddressSpace,
    fds: [Option<OpenFile>; MAX_FDS],
    heap_top: u64,
    vmas: [Vma; 8],
    vma_count: usize,
    alive: bool,
    exited: bool,
    exit_code: u32,
}

pub struct ProcessCell(UnsafeCell<Process>);

unsafe impl Sync for ProcessCell {}

static PROCESSES: [ProcessCell; MAX_PROCESSES] =
    [const { ProcessCell(UnsafeCell::new(Process::kernel())) }; MAX_PROCESSES];
static NEXT_PID: Mutex<u64> = Mutex::new(1);

impl Process {
    const fn kernel() -> Self {
        Self {
            pid: 0,
            parent: 0,
            pgid: 0,
            sid: 0,
            space: AddressSpace::empty(),
            fds: [const { None }; MAX_FDS],
            heap_top: 0,
            vmas: [Vma {
                start: 0,
                end: 0,
                writable: false,
                executable: false,
            }; 8],
            vma_count: 0,
            alive: false,
            exited: false,
            exit_code: 0,
        }
    }
}

pub fn alloc_process() -> Option<usize> {
    interrupts::without_interrupts(|| {
        let _guard = POOL_LOCK.lock();
        let mut next_pid = NEXT_PID.lock();
        let handle =
            (1..MAX_PROCESSES).find(|&index| unsafe { !(*PROCESSES[index].0.get()).alive })?;
        let space = AddressSpace::new_kernel_clone();
        unsafe {
            let process = &mut *PROCESSES[handle].0.get();
            let mut fds = [const { None }; MAX_FDS];
            for fd in fds.iter_mut().take(3) {
                *fd = Some(OpenFile {
                    source: vfs::FileSource::Tty,
                    offset: 0,
                });
            }
            *process = Process {
                pid: *next_pid,
                parent: 0,
                pgid: *next_pid,
                sid: *next_pid,
                space,
                fds,
                heap_top: HEAP_BASE,
                vmas: [Vma {
                    start: 0,
                    end: 0,
                    writable: false,
                    executable: false,
                }; 8],
                vma_count: 0,
                alive: true,
                exited: false,
                exit_code: 0,
            };
        }
        info!("process {} allocated (handle {})", *next_pid, handle);
        *next_pid += 1;
        Some(handle)
    })
}

pub fn fork(parent_handle: usize, context: &ForkFrame) -> Option<u64> {
    interrupts::without_interrupts(|| {
        let _guard = POOL_LOCK.lock();
        let mut next_pid = NEXT_PID.lock();
        let child =
            (1..MAX_PROCESSES).find(|&index| unsafe { !(*PROCESSES[index].0.get()).alive })?;
        let space = AddressSpace::new_kernel_clone();
        let (fds, heap_top, vmas, vma_count, parent_pid, pgid, sid) = unsafe {
            let parent = &*PROCESSES[parent_handle].0.get();
            (
                parent.fds.clone(),
                parent.heap_top,
                parent.vmas,
                parent.vma_count,
                parent.pid,
                parent.pgid,
                parent.sid,
            )
        };
        unsafe {
            *PROCESSES[child].0.get() = Process {
                pid: *next_pid,
                parent: parent_pid,
                pgid,
                sid,
                space,
                fds,
                heap_top,
                vmas,
                vma_count,
                alive: true,
                exited: false,
                exit_code: 0,
            };
        }
        let src = unsafe { (*PROCESSES[parent_handle].0.get()).space.pml4_frame() };
        if let Some(src) = src {
            copy_user_space(src, child);
        }
        info!(
            "process {} forked from {} (handle {})",
            *next_pid, parent_pid, child
        );
        *next_pid += 1;
        let pid = unsafe { (*PROCESSES[child].0.get()).pid };
        drop(next_pid);
        drop(_guard);
        if !crate::task::spawn_fork_child(context, child) {
            unsafe { (*PROCESSES[child].0.get()).alive = false };
            return None;
        }
        Some(pid)
    })
}

fn copy_user_space(src: PhysFrame<Size4KiB>, child: usize) {
    let hhdm = paging::hhdm_offset();
    unsafe {
        let pml4 = &*((hhdm + src.start_address().as_u64()) as *const PageTable);
        for i in 0..256 {
            let e = pml4[i].clone();
            if !e.flags().contains(PageTableFlags::PRESENT) {
                continue;
            }
            let pdpt = &*((hhdm + e.addr().as_u64()) as *const PageTable);
            for j in 0..512 {
                let e = (*pdpt)[j].clone();
                if !e.flags().contains(PageTableFlags::PRESENT) {
                    continue;
                }
                let pd = &*((hhdm + e.addr().as_u64()) as *const PageTable);
                for k in 0..512 {
                    let e = (*pd)[k].clone();
                    if !e.flags().contains(PageTableFlags::PRESENT) {
                        continue;
                    }
                    let pt = &*((hhdm + e.addr().as_u64()) as *const PageTable);
                    for l in 0..512 {
                        let entry: PageTableEntry = (*pt)[l].clone();
                        if !entry.flags().contains(PageTableFlags::PRESENT) {
                            continue;
                        }
                        let Some(frame) = frame::alloc() else {
                            return;
                        };
                        let src_bytes = (hhdm + entry.addr().as_u64()) as *const u8;
                        let dst_bytes = (hhdm + frame.start_address().as_u64()) as *mut u8;
                        core::ptr::copy_nonoverlapping(src_bytes, dst_bytes, 0x1000);
                        let virt = VirtAddr::new(
                            ((i as u64) << 39)
                                | ((j as u64) << 30)
                                | ((k as u64) << 21)
                                | ((l as u64) << 12),
                        );
                        (*PROCESSES[child].0.get())
                            .space
                            .map_user_page(virt, frame, entry.flags());
                    }
                }
            }
        }
    }
}

pub fn exit_process(handle: usize, code: u64) {
    let my_pid = pid_of(handle);
    let _guard = POOL_LOCK.lock();
    for slot in PROCESSES.iter() {
        let process = unsafe { &mut *slot.0.get() };
        if process.alive && process.parent == my_pid {
            if process.exited {
                process.alive = false;
            } else {
                process.parent = 0;
            }
        }
    }
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    process.exited = true;
    process.exit_code = code as u32;
}

pub fn reap_child(me: usize, want_pid: i64) -> Option<(u64, u32)> {
    let my_pid = pid_of(me);
    let _guard = POOL_LOCK.lock();
    for slot in PROCESSES.iter().skip(1) {
        let process = unsafe { &mut *slot.0.get() };
        if process.alive
            && process.exited
            && process.parent == my_pid
            && (want_pid == -1 || want_pid == 0 || process.pid == want_pid as u64)
        {
            process.alive = false;
            return Some((process.pid, process.exit_code));
        }
    }
    None
}

pub fn prepare_exec(handle: usize) {
    let _guard = POOL_LOCK.lock();
    let space = AddressSpace::new_kernel_clone();
    unsafe {
        let process = &mut *PROCESSES[handle].0.get();
        process.space = space;
        process.heap_top = HEAP_BASE;
        process.vma_count = 0;
    }
    activate(handle);
}

pub fn write_exec_stack(handle: usize, args: &[Vec<u8>]) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut mapper = process.space.mapper().expect("exec mapper");
    let mut sp = crate::user::USER_STACK_TOP;
    let mut pointers = Vec::with_capacity(args.len());
    for arg in args {
        sp -= arg.len() as u64 + 1;
        write_user_bytes(&mut mapper, sp, arg);
        write_user_bytes(&mut mapper, sp + arg.len() as u64, &[0]);
        pointers.push(sp);
    }
    sp &= !0xf;
    let slots = args.len() as u64 + 3;
    let rsp = (sp - slots * 8) & !0xf;
    write_user_bytes(&mut mapper, rsp, &(args.len() as u64).to_le_bytes());
    for (index, pointer) in pointers.iter().enumerate() {
        write_user_bytes(
            &mut mapper,
            rsp + 8 + index as u64 * 8,
            &pointer.to_le_bytes(),
        );
    }
    write_user_bytes(&mut mapper, rsp + 8 + args.len() as u64 * 8, &[0; 16]);
    Some(rsp)
}

fn write_user_bytes(mapper: &mut OffsetPageTable<'static>, virt: u64, bytes: &[u8]) {
    let Some(physical) = mapper.translate_addr(VirtAddr::new(virt)) else {
        return;
    };
    let target = (crate::mem::paging::phys_to_virt(physical)).as_u64() as *mut u8;
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len()) };
}

pub fn setpgid(me: usize, pid: i64, pgid: i64) -> i64 {
    let my_pid = pid_of(me);
    let _guard = POOL_LOCK.lock();
    for slot in PROCESSES.iter() {
        let process = unsafe { &*slot.0.get() };
        if !process.alive {
            continue;
        }
        let target = if pid == 0 { my_pid } else { pid as u64 };
        if process.pid != target {
            continue;
        }
        let is_self = process.pid == my_pid;
        let is_child = process.parent == my_pid && !process.exited;
        if !is_self && !is_child {
            return -1;
        }
        let new_pgid = if pgid == 0 { target } else { pgid as u64 };
        if new_pgid != target {
            let mut group_exists = false;
            for other in PROCESSES.iter() {
                let other = unsafe { &*other.0.get() };
                if other.alive && other.pgid == new_pgid {
                    group_exists = true;
                    break;
                }
            }
            if !group_exists {
                return -3;
            }
        }
        unsafe {
            (*PROCESSES[find_handle(target)].0.get()).pgid = new_pgid;
        }
        return 0;
    }
    -3
}

fn find_handle(pid: u64) -> usize {
    for (index, slot) in PROCESSES.iter().enumerate() {
        let process = unsafe { &*slot.0.get() };
        if process.alive && process.pid == pid {
            return index;
        }
    }
    0
}

pub fn getpgid(me: usize, pid: i64) -> i64 {
    let my_pid = pid_of(me);
    let target = if pid == 0 { my_pid } else { pid as u64 };
    for slot in PROCESSES.iter() {
        let process = unsafe { &*slot.0.get() };
        if process.alive && process.pid == target {
            return process.pgid as i64;
        }
    }
    -3
}

pub fn setsid(me: usize) -> i64 {
    let process = unsafe { &*PROCESSES[me].0.get() };
    let pid = process.pid;
    if process.pgid == pid {
        return -1;
    }
    for slot in PROCESSES.iter() {
        let other = unsafe { &*slot.0.get() };
        if other.alive && other.sid == pid {
            return -1;
        }
    }
    unsafe {
        let process = &mut *PROCESSES[me].0.get();
        process.sid = pid;
        process.pgid = pid;
    }
    pid as i64
}

pub fn getsid(me: usize, pid: i64) -> i64 {
    let my_pid = pid_of(me);
    let target = if pid == 0 { my_pid } else { pid as u64 };
    for slot in PROCESSES.iter() {
        let process = unsafe { &*slot.0.get() };
        if process.alive && process.pid == target {
            return process.sid as i64;
        }
    }
    -3
}

pub fn is_exited(handle: usize) -> bool {
    unsafe { (*PROCESSES[handle].0.get()).exited }
}

pub fn has_children(me: usize, want_pid: i64) -> bool {
    let my_pid = pid_of(me);
    let my_pgid = unsafe { (*PROCESSES[me].0.get()).pgid };
    for slot in PROCESSES[1..].iter() {
        let process = unsafe { &*slot.0.get() };
        let matches = want_pid == -1
            || (want_pid == 0 && process.pgid == my_pgid)
            || (want_pid < -1 && process.pgid == (-want_pid) as u64)
            || process.pid == want_pid as u64;
        if process.alive && !process.exited && process.parent == my_pid && matches {
            return true;
        }
    }
    false
}

pub fn pid_of(handle: usize) -> u64 {
    unsafe { (*PROCESSES[handle].0.get()).pid }
}

pub fn activate(handle: usize) {
    unsafe { (*PROCESSES[handle].0.get()).space.activate() };
}

pub fn open(handle: usize, name: &str, create: bool) -> Option<u64> {
    let source = vfs::open(name, create)?;
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile { source, offset: 0 });
    Some(slot as u64)
}

pub fn pipefds(handle: usize, ids: (usize, usize)) -> Option<(u64, u64)> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let first = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    let second = (first + 1..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[first] = Some(OpenFile {
        source: vfs::FileSource::PipeRead(ids.0),
        offset: 0,
    });
    process.fds[second] = Some(OpenFile {
        source: vfs::FileSource::PipeWrite(ids.1),
        offset: 0,
    });
    Some((first as u64, second as u64))
}

pub fn dup_fd(handle: usize, fd: u64) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let source = process.fds.get(fd as usize)?.as_ref()?.source.clone();
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile { source, offset: 0 });
    Some(slot as u64)
}

pub fn dup2_fd(handle: usize, fd: u64, new_fd: u64) -> Option<u64> {
    if new_fd >= MAX_FDS as u64 {
        return None;
    }
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let source = process.fds.get(fd as usize)?.as_ref()?.source.clone();
    if let Some(existing) = &mut process.fds[new_fd as usize] {
        vfs::close(&existing.source);
    }
    let wrapped = OpenFile { source, offset: 0 };
    process.fds[new_fd as usize] = Some(wrapped);
    Some(new_fd)
}

pub fn fd_source(handle: usize, fd: u64) -> Option<vfs::FileSource> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    process
        .fds
        .get(fd as usize)?
        .as_ref()
        .map(|file| file.source.clone())
}

pub fn fd_offset(handle: usize, fd: u64) -> Option<u64> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    process
        .fds
        .get(fd as usize)?
        .as_ref()
        .map(|file| file.offset as u64)
}

pub fn open_udp(handle: usize, socket: smoltcp::iface::SocketHandle) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile {
        source: vfs::FileSource::Udp(socket),
        offset: 0,
    });
    Some(slot as u64)
}

pub fn udp_handle(handle: usize, fd: u64) -> Option<smoltcp::iface::SocketHandle> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    match process.fds.get(fd as usize)? {
        Some(file) => match file.source {
            vfs::FileSource::Udp(socket) => Some(socket),
            _ => None,
        },
        None => None,
    }
}

pub fn write(handle: usize, fd: u64, buf: &[u8]) -> i64 {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let Some(slot) = process.fds.get_mut(fd as usize) else {
        return EBADF;
    };
    let Some(file) = slot else {
        return EBADF;
    };
    let written = vfs::write(&mut file.source, file.offset, buf) as i64;
    if written > 0 {
        file.offset += written as usize;
    }
    written
}

pub fn read(handle: usize, fd: u64, buf: &mut [u8]) -> i64 {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let Some(slot) = process.fds.get_mut(fd as usize) else {
        return EBADF;
    };
    let Some(file) = slot else {
        return EBADF;
    };
    let count = vfs::read(&file.source, file.offset, buf);
    if count > 0 {
        file.offset += count as usize;
    }
    count
}

pub fn close(handle: usize, fd: u64) -> i64 {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let Some(slot) = process.fds.get_mut(fd as usize) else {
        return EBADF;
    };
    if slot.is_none() {
        return EBADF;
    }
    let file = slot.take().expect("open fd");
    crate::fs::vfs::close(&file.source);
    0_i64
}

pub fn brk(handle: usize, addr: VirtAddr) -> u64 {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let target = addr.as_u64() & !0xfff;
    if !(HEAP_BASE..HEAP_LIMIT).contains(&target) {
        return process.heap_top;
    }
    if process.vma_count == 0 {
        process.vmas[0] = Vma {
            start: HEAP_BASE,
            end: HEAP_BASE,
            writable: true,
            executable: false,
        };
        process.vma_count = 1;
    }
    let heap_end = process.vmas[0].end;
    if target > heap_end {
        let mut cursor = heap_end;
        while cursor < target {
            let Some(frame) = frame::alloc() else {
                break;
            };
            process.space.map_user_page(
                VirtAddr::new(cursor),
                frame,
                PageTableFlags::PRESENT
                    | PageTableFlags::WRITABLE
                    | PageTableFlags::USER_ACCESSIBLE
                    | PageTableFlags::NO_EXECUTE,
            );
            cursor += 0x1000;
        }
        process.vmas[0].end = cursor;
    } else if target < heap_end {
        let mut cursor = heap_end;
        while cursor > target {
            cursor -= 0x1000;
            let page = x86_64::structures::paging::Page::containing_address(VirtAddr::new(cursor));
            if let Ok((freed, _flush)) = process.space.mapper().expect("process mapper").unmap(page)
            {
                frame::free(freed);
            }
        }
        process.vmas[0].end = cursor;
    }
    process.heap_top = process.vmas[0].end;
    process.heap_top
}

pub fn mmap(handle: usize, _addr: u64, length: u64, prot: u64) -> i64 {
    if length == 0 {
        return -22;
    }
    let pages = (length + 0xfff) & !0xfff;
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut candidate = MMAP_BASE;
    loop {
        if candidate + pages > MMAP_LIMIT {
            return -12;
        }
        let mut overlap = false;
        for vma in process.vmas[..process.vma_count].iter() {
            if candidate < vma.end && vma.start < candidate + pages {
                candidate = (vma.end + 0xfff) & !0xfff;
                overlap = true;
                break;
            }
        }
        if !overlap {
            break;
        }
    }
    if process.vma_count == process.vmas.len() {
        return -12;
    }
    let vma = Vma {
        start: candidate,
        end: candidate + pages,
        writable: prot & 2 != 0,
        executable: prot & 4 != 0,
    };
    map_vma(&mut process.space, &vma);
    process.vmas[process.vma_count] = vma;
    process.vma_count += 1;
    candidate as i64
}

fn map_vma(space: &mut AddressSpace, vma: &Vma) {
    let mut flags =
        PageTableFlags::PRESENT | PageTableFlags::USER_ACCESSIBLE | PageTableFlags::NO_EXECUTE;
    if vma.writable {
        flags |= PageTableFlags::WRITABLE;
    }
    if vma.executable {
        flags &= !PageTableFlags::NO_EXECUTE;
    }
    let mut cursor = vma.start;
    while cursor < vma.end {
        let Some(frame) = frame::alloc() else {
            return;
        };
        space.map_user_page(VirtAddr::new(cursor), frame, flags);
        let zero = paging::phys_to_virt(frame.start_address());
        unsafe { core::ptr::write_bytes(zero.as_u64() as *mut u8, 0, 0x1000) };
        cursor += 0x1000;
    }
}

pub fn munmap(handle: usize, addr: u64, length: u64) -> i64 {
    if length == 0 || addr % 0x1000 != 0 {
        return -22;
    }
    let pages = (length + 0xfff) & !0xfff;
    let end = addr + pages;
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut index = 0usize;
    while index < process.vma_count {
        let vma = process.vmas[index];
        if addr >= vma.start && end <= vma.end {
            let mut mapper = process.space.mapper().expect("process mapper");
            let mut cursor = addr;
            while cursor < end {
                let page =
                    x86_64::structures::paging::Page::containing_address(VirtAddr::new(cursor));
                if let Ok((freed, _flush)) = mapper.unmap(page) {
                    frame::free(freed);
                }
                cursor += 0x1000;
            }
            if addr == vma.start && end == vma.end {
                let remaining = process.vma_count - index - 1;
                for shift in 0..remaining {
                    process.vmas[index + shift] = process.vmas[index + shift + 1];
                }
                process.vma_count -= 1;
            } else if addr == vma.start {
                process.vmas[index].start = end;
            } else if end == vma.end {
                process.vmas[index].end = addr;
            }
            return 0;
        }
        index += 1;
    }
    -22
}

pub fn space_of(handle: usize) -> &'static mut AddressSpace {
    unsafe { &mut (*PROCESSES[handle].0.get()).space }
}

static POOL_LOCK: Mutex<()> = Mutex::new(());
