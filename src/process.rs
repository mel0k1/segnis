use core::cell::UnsafeCell;

use log::info;
use spin::Mutex;
use x86_64::instructions::interrupts;
use x86_64::structures::paging::PageTableFlags;

use x86_64::VirtAddr;

use crate::fs::initfs;
use crate::mem::aspace::AddressSpace;
use crate::mem::frame;

const MAX_PROCESSES: usize = 16;
const MAX_FDS: usize = 8;
pub const KERNEL_PROCESS: usize = 0;
pub const HEAP_BASE: u64 = 0x5000_0000;

const EBADF: i64 = -9;

pub struct OpenFile {
    source: usize,
    offset: usize,
}

pub struct Process {
    pid: u64,
    space: AddressSpace,
    fds: [Option<OpenFile>; MAX_FDS],
    heap_top: u64,
    alive: bool,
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
            space: AddressSpace::empty(),
            fds: [const { None }; MAX_FDS],
            heap_top: 0,
            alive: false,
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
            *process = Process {
                pid: *next_pid,
                space,
                fds: [const { None }; MAX_FDS],
                heap_top: HEAP_BASE,
                alive: true,
            };
        }
        info!("process {} allocated (handle {})", *next_pid, handle);
        *next_pid += 1;
        Some(handle)
    })
}

pub fn pid_of(handle: usize) -> u64 {
    unsafe { (*PROCESSES[handle].0.get()).pid }
}

pub fn activate(handle: usize) {
    unsafe { (*PROCESSES[handle].0.get()).space.activate() };
}

pub fn open(handle: usize, name: &str) -> Option<u64> {
    let index = initfs::lookup(name)?;
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile {
        source: index,
        offset: 0,
    });
    Some(slot as u64)
}

pub fn read(handle: usize, fd: u64, buf: &mut [u8]) -> i64 {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let Some(slot) = process.fds.get_mut(fd as usize) else {
        return EBADF;
    };
    let Some(file) = slot else {
        return EBADF;
    };
    let count = initfs::read(file.source, file.offset, buf);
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
    *slot = None;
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
