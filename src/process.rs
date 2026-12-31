use core::cell::UnsafeCell;

use log::info;
use spin::Mutex;
use x86_64::instructions::interrupts;
use x86_64::structures::paging::{PageTableFlags, PhysFrame, Size4KiB};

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

const EBADF: i64 = -9;

#[derive(Clone)]
pub struct OpenFile {
    source: vfs::FileSource,
    offset: usize,
}

pub struct Process {
    pid: u64,
    parent: u64,
    space: AddressSpace,
    fds: [Option<OpenFile>; MAX_FDS],
    heap_top: u64,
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
            space: AddressSpace::empty(),
            fds: [const { None }; MAX_FDS],
            heap_top: 0,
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
                space,
                fds,
                heap_top: HEAP_BASE,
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
        let (fds, heap_top, parent_pid) = unsafe {
            let parent = &*PROCESSES[parent_handle].0.get();
            (parent.fds.clone(), parent.heap_top, parent.pid)
        };
        unsafe {
            *PROCESSES[child].0.get() = Process {
                pid: *next_pid,
                parent: parent_pid,
                space,
                fds,
                heap_top,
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

pub fn is_exited(handle: usize) -> bool {
    unsafe { (*PROCESSES[handle].0.get()).exited }
}

pub fn has_children(me: usize) -> bool {
    let my_pid = pid_of(me);
    for slot in PROCESSES[1..].iter() {
        let process = unsafe { &*slot.0.get() };
        if process.alive && !process.exited && process.parent == my_pid {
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
    file.offset += count;
    count as i64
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
    if target < HEAP_BASE {
        return process.heap_top;
    }
    while process.heap_top < target {
        let Some(frame) = frame::alloc() else {
            return process.heap_top;
        };
        process.space.map_user_page(
            VirtAddr::new(process.heap_top),
            frame,
            PageTableFlags::PRESENT
                | PageTableFlags::WRITABLE
                | PageTableFlags::USER_ACCESSIBLE
                | PageTableFlags::NO_EXECUTE,
        );
        process.heap_top += 0x1000;
    }
    process.heap_top
}

pub fn space_of(handle: usize) -> &'static mut AddressSpace {
    unsafe { &mut (*PROCESSES[handle].0.get()).space }
}

static POOL_LOCK: Mutex<()> = Mutex::new(());
