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

const MAX_PROCESSES: usize = 64;
const MAX_FDS: usize = 256;
pub const KERNEL_PROCESS: usize = 0;
pub const HEAP_BASE: u64 = 0x5000_0000;
pub const HEAP_LIMIT: u64 = 0x5800_0000;
pub const MMAP_BASE: u64 = 0x6000_0000;
pub const MMAP_LIMIT: u64 = 0x6800_0000;

#[derive(Clone, Copy)]
pub struct Vma {
    pub start: u64,
    pub end: u64,
    pub prot: u8,
    pub shared: bool,
}

const EBADF: i64 = -9;

#[derive(Clone)]
pub struct OpenFile {
    source: vfs::FileSource,
    offset: usize,
    fd_flags: u32,
    file_flags: u32,
}

pub const FD_CLOEXEC: u32 = 1;
pub const O_CLOEXEC: u32 = 0x80000;
pub const O_NONBLOCK: u32 = 0x800;
pub const O_APPEND: u32 = 0x400;
pub const O_TRUNC: u32 = 0x200;
pub const O_CREAT: u32 = 0x40;

fn make_open_file(source: vfs::FileSource, file_flags: u32) -> OpenFile {
    OpenFile {
        source,
        offset: 0,
        fd_flags: (file_flags & O_CLOEXEC) >> 19,
        file_flags: file_flags & !O_CLOEXEC,
    }
}

#[derive(Clone, Copy)]
pub struct SigEntry {
    pub handler: u64,
    pub restorer: u64,
    pub flags: u32,
    pub mask: u64,
}

pub struct Process {
    pid: u64,
    parent: u64,
    pgid: u64,
    sid: u64,
    space: AddressSpace,
    fds: [Option<OpenFile>; MAX_FDS],
    heap_top: u64,
    vmas: [Vma; 16],
    vma_count: usize,
    exe_name: alloc::string::String,
    cmdline: alloc::vec::Vec<u8>,
    heap_base: u64,
    mmap_base: u64,
    alive: bool,
    exited: bool,
    exit_code: u32,
    post_exec: bool,
    fs_base: u64,
    sig_handlers: [SigEntry; 64],
    sig_pending: u64,
    sig_blocked: u64,
    signal_death: u8,
    cwd: alloc::string::String,
    itimers: [(u64, u64); 3],
}

pub const fn empty_vmas() -> [Vma; 16] {
    [Vma {
        start: 0,
        end: 0,
        prot: 0,
        shared: false,
    }; 16]
}

pub const fn empty_handlers() -> [SigEntry; 64] {
    [SigEntry {
        handler: 0,
        restorer: 0,
        flags: 0,
        mask: 0,
    }; 64]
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
            vmas: empty_vmas(),
            vma_count: 0,
            alive: false,
            exited: false,
            exit_code: 0,
            post_exec: false,
            fs_base: 0,
            sig_handlers: empty_handlers(),
            sig_pending: 0,
            sig_blocked: 0,
            signal_death: 0,
            exe_name: alloc::string::String::new(),
            cmdline: Vec::new(),
            heap_base: 0,
            mmap_base: 0,
            cwd: alloc::string::String::new(),
            itimers: [(0, 0); 3],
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
                    fd_flags: 0,
                    file_flags: 2,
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
                vmas: empty_vmas(),
                vma_count: 0,
                alive: true,
                exited: false,
                exit_code: 0,
                post_exec: false,
                fs_base: 0,
                sig_handlers: empty_handlers(),
                sig_pending: 0,
                sig_blocked: 0,
                signal_death: 0,
                exe_name: alloc::string::String::new(),
                cmdline: Vec::new(),
                heap_base: HEAP_BASE,
                mmap_base: MMAP_BASE,
                cwd: alloc::string::String::new(),
                itimers: [(0, 0); 3],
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
        let (
            fds,
            heap_top,
            vmas,
            vma_count,
            parent_pid,
            pgid,
            sid,
            fs_base,
            handlers,
            blocked,
            cwd,
            heap_base,
            mmap_base,
        ) = unsafe {
            let parent = &*PROCESSES[parent_handle].0.get();
            (
                parent.fds.clone(),
                parent.heap_top,
                parent.vmas,
                parent.vma_count,
                parent.pid,
                parent.pgid,
                parent.sid,
                parent.fs_base,
                parent.sig_handlers,
                parent.sig_blocked,
                parent.cwd.clone(),
                parent.heap_base,
                parent.mmap_base,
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
                post_exec: true,
                fs_base,
                sig_handlers: handlers,
                sig_pending: 0,
                sig_blocked: blocked,
                signal_death: 0,
                exe_name: alloc::string::String::new(),
                cmdline: Vec::new(),
                heap_base,
                mmap_base,
                cwd,
                itimers: [(0, 0); 3],
            };
        }
        let src = unsafe { (*PROCESSES[parent_handle].0.get()).space.pml4_frame() };
        if let Some(src) = src {
            copy_user_space(src, parent_handle, child);
        }
        map_shared_vmas(parent_handle, child);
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

fn copy_user_space(src: PhysFrame<Size4KiB>, parent_handle: usize, child: usize) {
    let hhdm = paging::hhdm_offset();
    let shared: Vec<(u64, u64)> = {
        let parent = unsafe { &*PROCESSES[parent_handle].0.get() };
        parent.vmas[..parent.vma_count]
            .iter()
            .filter(|vma| vma.shared)
            .map(|vma| (vma.start, vma.end))
            .collect()
    };
    let mut demoted: Vec<u64> = Vec::new();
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
                    let pt_phys = e.addr().as_u64();
                    let pt = &*((hhdm + pt_phys) as *const PageTable);
                    for l in 0..512 {
                        let entry: PageTableEntry = (*pt)[l].clone();
                        if !entry.flags().contains(PageTableFlags::PRESENT) {
                            continue;
                        }
                        let virt = VirtAddr::new(
                            ((i as u64) << 39)
                                | ((j as u64) << 30)
                                | ((k as u64) << 21)
                                | ((l as u64) << 12),
                        );
                        if shared
                            .iter()
                            .any(|(start, end)| virt.as_u64() >= *start && virt.as_u64() < *end)
                        {
                            continue;
                        }
                        let mut flags = entry.flags();
                        if flags.contains(PageTableFlags::WRITABLE) {
                            flags.remove(PageTableFlags::WRITABLE);
                            let slot = ((hhdm + pt_phys) as *mut u64).add(l);
                            *slot &= !2u64;
                            demoted.push(virt.as_u64());
                        }
                        let frame = PhysFrame::<Size4KiB>::containing_address(entry.addr());
                        let child_mapper = (*PROCESSES[child].0.get())
                            .space
                            .mapper()
                            .expect("child mapper");
                        if child_mapper
                            .translate_page(
                                x86_64::structures::paging::Page::<Size4KiB>::containing_address(
                                    virt,
                                ),
                            )
                            .is_ok()
                        {
                            continue;
                        }
                        (*PROCESSES[child].0.get())
                            .space
                            .map_user_page(virt, frame, flags);
                    }
                }
            }
        }
    }
    for virt in demoted {
        x86_64::instructions::tlb::flush(VirtAddr::new(virt));
    }
}

fn map_shared_vmas(parent_handle: usize, child: usize) {
    let shared: Vec<(u64, u64)> = {
        let parent = unsafe { &*PROCESSES[parent_handle].0.get() };
        parent.vmas[..parent.vma_count]
            .iter()
            .filter(|vma| vma.shared)
            .map(|vma| (vma.start, vma.end))
            .collect()
    };
    if shared.is_empty() {
        return;
    }
    let parent_space = unsafe { &*PROCESSES[parent_handle].0.get() };
    let mapper = parent_space.space.mapper().expect("shared mapper");
    for (start, end) in shared {
        let mut cursor = start & !0xfff;
        while cursor < end {
            let page = x86_64::structures::paging::Page::<Size4KiB>::containing_address(
                VirtAddr::new(cursor),
            );
            if let Ok(frame) = mapper.translate_page(page) {
                let child_mapper = unsafe {
                    (*PROCESSES[child].0.get())
                        .space
                        .mapper()
                        .expect("shared child mapper")
                };
                if child_mapper.translate_page(page).is_ok() {
                    continue;
                }
                unsafe {
                    (*PROCESSES[child].0.get()).space.map_user_page(
                        VirtAddr::new(cursor),
                        frame,
                        flags_for_shared(),
                    )
                };
            }
            cursor += 0x1000;
        }
    }
}

fn flags_for_shared() -> PageTableFlags {
    PageTableFlags::PRESENT | PageTableFlags::USER_ACCESSIBLE | PageTableFlags::WRITABLE
}

pub fn exit_process(handle: usize, code: u64) {
    let my_pid = pid_of(handle);
    {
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
            let status = if process.signal_death != 0 {
                process.signal_death as u32
            } else {
                process.exit_code << 8
            };
            return Some((process.pid, status));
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
        process.post_exec = true;
        let rand = crate::arch::time::rand_u64();
        process.heap_base = HEAP_BASE + (rand % 512) * 0x10000;
        process.mmap_base = MMAP_BASE + ((rand >> 16) % 8192) * 0x1000;
        process.heap_top = process.heap_base;
        process.vma_count = 0;
    }
    activate(handle);
}

pub fn write_exec_stack(
    handle: usize,
    args: &[Vec<u8>],
    env: &[Vec<u8>],
    auxv: &[(u64, u64)],
    execfn: &[u8],
) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut mapper = process.space.mapper().expect("exec mapper");
    let mut sp = crate::user::USER_STACK_TOP;
    let mut arg_ptrs = Vec::with_capacity(args.len());
    for arg in args {
        sp -= arg.len() as u64 + 1;
        write_user_bytes(&mut mapper, sp, arg);
        write_user_bytes(&mut mapper, sp + arg.len() as u64, &[0]);
        arg_ptrs.push(sp);
    }
    let mut env_ptrs = Vec::with_capacity(env.len());
    for item in env {
        sp -= item.len() as u64 + 1;
        write_user_bytes(&mut mapper, sp, item);
        write_user_bytes(&mut mapper, sp + item.len() as u64, &[0]);
        env_ptrs.push(sp);
    }
    sp -= execfn.len() as u64 + 1;
    write_user_bytes(&mut mapper, sp, execfn);
    write_user_bytes(&mut mapper, sp + execfn.len() as u64, &[0]);
    let execfn_ptr = sp;
    sp -= 16;
    let random = crate::arch::time::ticks() ^ 0x9E37_79B9_7F4A_7C15;
    write_user_bytes(&mut mapper, sp, &random.to_le_bytes());
    write_user_bytes(&mut mapper, sp + 8, &(!random).to_le_bytes());
    let random_ptr = sp;
    let mut entries = alloc::vec::Vec::with_capacity(auxv.len() + 3);
    entries.extend_from_slice(auxv);
    entries.push((25, random_ptr));
    entries.push((31, execfn_ptr));
    entries.push((0, 0));
    let slots = 1usize + arg_ptrs.len() + 1 + env_ptrs.len() + 1 + entries.len() * 2;
    sp &= !0xf;
    let rsp = (sp - slots as u64 * 8) & !0xf;
    let mut cursor = rsp;
    write_user_bytes(&mut mapper, cursor, &(args.len() as u64).to_le_bytes());
    cursor += 8;
    for pointer in &arg_ptrs {
        write_user_bytes(&mut mapper, cursor, &pointer.to_le_bytes());
        cursor += 8;
    }
    write_user_bytes(&mut mapper, cursor, &0u64.to_le_bytes());
    cursor += 8;
    for pointer in &env_ptrs {
        write_user_bytes(&mut mapper, cursor, &pointer.to_le_bytes());
        cursor += 8;
    }
    write_user_bytes(&mut mapper, cursor, &0u64.to_le_bytes());
    cursor += 8;
    for (key, value) in &entries {
        write_user_bytes(&mut mapper, cursor, &key.to_le_bytes());
        cursor += 8;
        write_user_bytes(&mut mapper, cursor, &value.to_le_bytes());
        cursor += 8;
    }
    write_user_bytes(&mut mapper, cursor, &[0; 16]);
    Some(rsp)
}

pub fn set_fs_base(handle: usize, base: u64) {
    unsafe {
        (*PROCESSES[handle].0.get()).fs_base = base;
    }
    x86_64::registers::model_specific::FsBase::write(VirtAddr::new(base));
}

pub fn fs_base_of(handle: usize) -> u64 {
    unsafe { (*PROCESSES[handle].0.get()).fs_base }
}

pub fn cwd_of(handle: usize) -> alloc::string::String {
    unsafe { (*PROCESSES[handle].0.get()).cwd.clone() }
}

pub fn setitimer(handle: usize, which: u64, interval_ns: u64, value_ns: u64) {
    let expiry = if value_ns == 0 {
        0
    } else {
        crate::arch::time::mono_ns().saturating_add(value_ns)
    };
    unsafe {
        (*PROCESSES[handle].0.get()).itimers[which as usize] = (interval_ns, expiry);
    }
}

pub fn getitimer(handle: usize, which: u64) -> (u64, u64) {
    let (interval, expiry) = unsafe { (*PROCESSES[handle].0.get()).itimers[which as usize] };
    if expiry == 0 {
        return (interval, 0);
    }
    let remaining = expiry.saturating_sub(crate::arch::time::mono_ns());
    (interval, remaining)
}

pub fn poll_itimers(handle: usize) {
    let (interval, expiry) = unsafe { (*PROCESSES[handle].0.get()).itimers[0] };
    if expiry == 0 || crate::arch::time::mono_ns() < expiry {
        return;
    }
    let next = if interval == 0 {
        0
    } else {
        expiry.saturating_add(interval)
    };
    unsafe {
        (*PROCESSES[handle].0.get()).itimers[0].1 = next;
    }
    sig_pending_post(handle, 14);
}

fn sig_pending_post(handle: usize, sig: u64) {
    unsafe {
        (*PROCESSES[handle].0.get()).sig_pending |= 1u64 << (sig - 1);
    }
}

pub fn set_cwd(handle: usize, path: alloc::string::String) {
    unsafe {
        (*PROCESSES[handle].0.get()).cwd = path;
    }
}

pub fn reset_fs_base(handle: usize) {
    set_fs_base(handle, 0);
}

pub fn sigaction_set(me: usize, sig: u64, entry: SigEntry) -> bool {
    if sig == 0 || sig > 64 {
        return false;
    }
    unsafe {
        (*PROCESSES[me].0.get()).sig_handlers[(sig - 1) as usize] = entry;
    }
    true
}

pub fn sigaction_get(me: usize, sig: u64) -> SigEntry {
    unsafe { (*PROCESSES[me].0.get()).sig_handlers[(sig - 1) as usize] }
}

pub fn sig_mask(me: usize, how: u64, mask: u64) -> u64 {
    let process = unsafe { &mut *PROCESSES[me].0.get() };
    match how {
        0 => process.sig_blocked |= mask,
        1 => process.sig_blocked &= !mask,
        2 => process.sig_blocked = mask,
        _ => {}
    }
    process.sig_blocked
}

pub fn post_signal(target_pid: u64, sig: u64) -> bool {
    let _guard = POOL_LOCK.lock();
    for slot in PROCESSES.iter().skip(1) {
        let process = unsafe { &mut *slot.0.get() };
        if process.alive && !process.exited && process.pid == target_pid {
            process.sig_pending |= 1u64 << (sig - 1);
            return true;
        }
    }
    false
}

fn default_terminate(sig: u64) -> bool {
    matches!(sig, 1..=6 | 8 | 9 | 11..=15 | 20..=24 | 29..=31)
}

pub enum SigDispatch {
    Death,
    Handler(u64, u64, u64),
    Ignore,
}

pub fn take_signal(me: usize) -> Option<SigDispatch> {
    let process = unsafe { &mut *PROCESSES[me].0.get() };
    let deliverable = process.sig_pending & !process.sig_blocked;
    if deliverable == 0 {
        return None;
    }
    let sig = deliverable.trailing_zeros() as u64 + 1;
    process.sig_pending &= !(1u64 << (sig - 1));
    let entry = process.sig_handlers[(sig - 1) as usize];
    if sig == 9 || (default_terminate(sig) && entry.handler == 0) {
        process.signal_death = sig as u8;
        process.sig_pending = 0;
        return Some(SigDispatch::Death);
    }
    if entry.handler <= 1 {
        return Some(SigDispatch::Ignore);
    }
    Some(SigDispatch::Handler(sig, entry.handler, entry.restorer))
}

pub fn signal_exit_requested(me: usize) -> bool {
    let process = unsafe { &*PROCESSES[me].0.get() };
    process.signal_death != 0
}

fn write_user_bytes(mapper: &mut OffsetPageTable<'static>, virt: u64, bytes: &[u8]) {
    let Some(physical) = mapper.translate_addr(VirtAddr::new(virt)) else {
        return;
    };
    let target = (crate::mem::paging::phys_to_virt(physical)).as_u64() as *mut u8;
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len()) };
}

pub fn vma_desc(handle: usize, addr: u64) -> alloc::string::String {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    for vma in process.vmas[..process.vma_count].iter() {
        if vma.start <= addr && addr < vma.end {
            return alloc::format!("vma {:#x}-{:#x} prot {}", vma.start, vma.end, vma.prot);
        }
    }
    alloc::format!("no vma for {:#x}", addr)
}

pub fn write_user_mem(handle: usize, virt: u64, bytes: &[u8]) -> bool {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mapper = process.space.mapper().expect("user mem mapper");
    let mut offset = 0usize;
    while offset < bytes.len() {
        let Some(physical) = mapper.translate_addr(VirtAddr::new(virt + offset as u64)) else {
            return false;
        };
        let page_left = 0x1000 - ((virt + offset as u64) & 0xfff) as usize;
        let count = bytes.len() - offset;
        let count = count.min(page_left);
        let target = (crate::mem::paging::phys_to_virt(physical)).as_u64() as *mut u8;
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), target, count);
        }
        offset += count;
    }
    true
}

pub fn read_user_mem(handle: usize, virt: u64, length: usize) -> Option<Vec<u8>> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mapper = process.space.mapper().expect("user mem mapper");
    let mut result = Vec::with_capacity(length);
    let mut offset = 0usize;
    while offset < length {
        let physical = mapper.translate_addr(VirtAddr::new(virt + offset as u64))?;
        let page_left = 0x1000 - ((virt + offset as u64) & 0xfff) as usize;
        let count = (length - offset).min(page_left);
        let source = (crate::mem::paging::phys_to_virt(physical)).as_u64() as *const u8;
        unsafe {
            for index in 0..count {
                result.push(*source.add(index));
            }
        }
        offset += count;
    }
    Some(result)
}

pub fn set_exec_info(handle: usize, exe_name: &str, cmdline: &[u8]) {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    process.exe_name = alloc::string::String::from(exe_name);
    process.cmdline = cmdline.to_vec();
}

#[allow(dead_code)]
pub fn exe_of(handle: usize) -> alloc::string::String {
    unsafe { (*PROCESSES[handle].0.get()).exe_name.clone() }
}

#[allow(dead_code)]
pub fn cmdline_of(handle: usize) -> Vec<u8> {
    unsafe { (*PROCESSES[handle].0.get()).cmdline.clone() }
}

pub fn add_vma(handle: usize, start: u64, end: u64, prot: u8) -> bool {
    let _guard = POOL_LOCK.lock();
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    if start >= end || process.vma_count == process.vmas.len() {
        return false;
    }
    process.vmas[process.vma_count] = Vma {
        start,
        end,
        prot,
        shared: false,
    };
    process.vma_count += 1;
    true
}

pub fn vma_writable_at(handle: usize, virt: u64) -> bool {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    process.vmas[..process.vma_count]
        .iter()
        .any(|vma| virt >= vma.start && virt < vma.end && vma.prot & 2 != 0)
}

pub fn set_signal_death(handle: usize, sig: u8) {
    unsafe { (*PROCESSES[handle].0.get()).signal_death = sig };
}

pub fn procfs_content(kind: u8) -> Option<Vec<u8>> {
    let me = crate::task::current_process();
    let process = unsafe { &*PROCESSES[me].0.get() };
    match kind {
        1 => {
            let total = frame::total_frames() * 4;
            let used = frame::used_frames() * 4;
            Some(
                alloc::format!(
                    "MemTotal: {} kB\nMemFree: {} kB\nMemUsed: {} kB\n",
                    total,
                    total.saturating_sub(used),
                    used
                )
                .into_bytes(),
            )
        }
        2 => Some(process.cmdline.clone()),
        3 => {
            let mut text = alloc::string::String::new();
            for vma in process.vmas[..process.vma_count].iter() {
                let perms = alloc::format!(
                    "{}{}{}p",
                    if vma.prot & 1 != 0 { 'r' } else { '-' },
                    if vma.prot & 2 != 0 { 'w' } else { '-' },
                    if vma.prot & 4 != 0 { 'x' } else { '-' }
                );
                let label = if vma.start == process.heap_base {
                    "[heap]"
                } else if vma.end == crate::user::USER_STACK_TOP {
                    "[stack]"
                } else {
                    ""
                };
                text.push_str(&alloc::format!(
                    "{:016x}-{:016x} {} 00000000 00:00 0 {}\n",
                    vma.start,
                    vma.end,
                    perms,
                    label
                ));
            }
            Some(text.into_bytes())
        }
        4 => {
            let mut bytes = process.exe_name.clone().into_bytes();
            bytes.push(0);
            Some(bytes)
        }
        _ => None,
    }
}

pub fn procfs_size(kind: u8) -> u64 {
    procfs_content(kind)
        .map(|bytes| bytes.len() as u64)
        .unwrap_or(0)
}

pub fn pgid_of(handle: usize) -> u64 {
    unsafe { (*PROCESSES[handle].0.get()).pgid }
}

pub fn group_members(my_pid: u64, pgid: u64) -> Vec<u64> {
    let mut members = Vec::new();
    let _guard = POOL_LOCK.lock();
    for slot in PROCESSES.iter().skip(1) {
        let process = unsafe { &*slot.0.get() };
        if process.alive && !process.exited && process.pgid == pgid && process.pid != my_pid {
            members.push(process.pid);
        }
    }
    members.push(my_pid);
    members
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
        if process.alive && process.parent == my_pid && matches {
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

pub fn open(handle: usize, name: &str, flags: u32) -> Option<u64> {
    let create = flags & O_CREAT != 0;
    let mut source = vfs::open(name, create)?;
    if flags & O_TRUNC != 0 {
        vfs::truncate(&mut source);
    }
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(make_open_file(source, flags));
    Some(slot as u64)
}

pub fn pipefds(handle: usize, ids: (usize, usize)) -> Option<(u64, u64)> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let first = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    let second = (first + 1..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[first] = Some(OpenFile {
        source: vfs::FileSource::PipeRead(ids.0),
        offset: 0,
        fd_flags: 0,
        file_flags: 0,
    });
    process.fds[second] = Some(OpenFile {
        source: vfs::FileSource::PipeWrite(ids.1),
        offset: 0,
        fd_flags: 0,
        file_flags: 1,
    });
    Some((first as u64, second as u64))
}

pub fn dup_fd(handle: usize, fd: u64) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let file = process.fds.get(fd as usize)?.as_ref()?.clone();
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(file);
    Some(slot as u64)
}

pub fn dup_fd_from(handle: usize, fd: u64, min_fd: u64, cloexec: bool) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut file = process.fds.get(fd as usize)?.as_ref()?.clone();
    if cloexec {
        file.fd_flags |= FD_CLOEXEC;
    }
    let start = min_fd as usize;
    let slot = (start..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(file);
    Some(slot as u64)
}

pub fn dup2_fd(handle: usize, fd: u64, new_fd: u64) -> Option<u64> {
    dup2_fd_flags(handle, fd, new_fd, 0)
}

pub fn dup2_fd_flags(handle: usize, fd: u64, new_fd: u64, file_flags: u32) -> Option<u64> {
    if new_fd >= MAX_FDS as u64 {
        return None;
    }
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut file = process.fds.get(fd as usize)?.as_ref()?.clone();
    if let Some(existing) = &mut process.fds[new_fd as usize] {
        vfs::close(&existing.source);
    }
    if file_flags & O_CLOEXEC != 0 {
        file.fd_flags |= FD_CLOEXEC;
    }
    process.fds[new_fd as usize] = Some(file);
    Some(new_fd)
}

pub fn fd_offset(handle: usize, fd: u64) -> Option<u64> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    let file = process.fds.get(fd as usize)?.as_ref()?;
    Some(file.offset as u64)
}

pub fn fd_seek(handle: usize, fd: u64, offset: u64) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let file = process.fds.get_mut(fd as usize)?.as_mut()?;
    file.offset = offset as usize;
    Some(offset)
}

pub fn fd_flags_get(handle: usize, fd: u64) -> Option<u32> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    Some(process.fds.get(fd as usize)?.as_ref()?.fd_flags)
}

pub fn fd_flags_set(handle: usize, fd: u64, flags: u32) -> bool {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let Some(file) = process
        .fds
        .get_mut(fd as usize)
        .and_then(|slot| slot.as_mut())
    else {
        return false;
    };
    file.fd_flags = flags & FD_CLOEXEC;
    true
}

pub fn file_flags_get(handle: usize, fd: u64) -> Option<u32> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    Some(process.fds.get(fd as usize)?.as_ref()?.file_flags)
}

pub fn file_flags_set(handle: usize, fd: u64, flags: u32) -> bool {
    const SETTABLE: u32 = O_APPEND | O_NONBLOCK | 0x2000 | 0x40 | 0x100000;
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let Some(file) = process
        .fds
        .get_mut(fd as usize)
        .and_then(|slot| slot.as_mut())
    else {
        return false;
    };
    file.file_flags = (file.file_flags & !SETTABLE) | (flags & SETTABLE);
    true
}

#[allow(dead_code)]
pub fn file_flags_add(handle: usize, fd: u64, flags: u32) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut file = process.fds.get(fd as usize)?.as_ref()?.clone();
    file.file_flags |= flags;
    process.fds[fd as usize] = Some(file);
    Some(fd)
}

pub fn fd_open(handle: usize, fd: u64) -> bool {
    let fd = fd as usize;
    if fd >= MAX_FDS {
        return false;
    }
    unsafe { (*PROCESSES[handle].0.get()).fds[fd].is_some() }
}

pub fn fd_source(handle: usize, fd: u64) -> Option<vfs::FileSource> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    process
        .fds
        .get(fd as usize)?
        .as_ref()
        .map(|file| file.source.clone())
}

pub fn open_epoll(handle: usize, id: usize) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile {
        source: vfs::FileSource::Epoll(id),
        offset: 0,
        fd_flags: 0,
        file_flags: 2,
    });
    Some(slot as u64)
}

pub fn epoll_handle(handle: usize, fd: u64) -> Option<usize> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    match process.fds.get(fd as usize)? {
        Some(file) => match file.source {
            vfs::FileSource::Epoll(id) => Some(id),
            _ => None,
        },
        None => None,
    }
}

pub fn open_timer(handle: usize, id: usize) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile {
        source: vfs::FileSource::Timer(id),
        offset: 0,
        fd_flags: 0,
        file_flags: 2,
    });
    Some(slot as u64)
}

pub fn timer_handle(handle: usize, fd: u64) -> Option<usize> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    match process.fds.get(fd as usize)? {
        Some(file) => match file.source {
            vfs::FileSource::Timer(id) => Some(id),
            _ => None,
        },
        None => None,
    }
}

pub fn open_tcp(handle: usize, socket: smoltcp::iface::SocketHandle) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile {
        source: vfs::FileSource::Tcp(socket),
        offset: 0,
        fd_flags: 0,
        file_flags: 2,
    });
    Some(slot as u64)
}

pub fn tcp_handle(handle: usize, fd: u64) -> Option<smoltcp::iface::SocketHandle> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    match process.fds.get(fd as usize)? {
        Some(file) => match file.source {
            vfs::FileSource::Tcp(socket) => Some(socket),
            _ => None,
        },
        None => None,
    }
}

pub fn open_unix(handle: usize, id: usize) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile {
        source: vfs::FileSource::Unix(id),
        offset: 0,
        fd_flags: 0,
        file_flags: 2,
    });
    Some(slot as u64)
}

pub fn unix_handle(handle: usize, fd: u64) -> Option<usize> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    match process.fds.get(fd as usize)? {
        Some(file) => match file.source {
            vfs::FileSource::Unix(id) => Some(id),
            _ => None,
        },
        None => None,
    }
}

pub fn dup_source_into(target: usize, source: &vfs::FileSource) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[target].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile {
        source: source.clone(),
        offset: 0,
        fd_flags: 0,
        file_flags: 2,
    });
    Some(slot as u64)
}

pub fn fd_source_of(handle: usize, fd: u64) -> Option<vfs::FileSource> {
    let process = unsafe { &*PROCESSES[handle].0.get() };
    process
        .fds
        .get(fd as usize)?
        .as_ref()
        .map(|file| file.source.clone())
}

pub fn open_udp(handle: usize, socket: smoltcp::iface::SocketHandle) -> Option<u64> {
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let slot = (0..MAX_FDS).find(|&i| process.fds[i].is_none())?;
    process.fds[slot] = Some(OpenFile {
        source: vfs::FileSource::Udp(socket),
        offset: 0,
        fd_flags: 0,
        file_flags: 2,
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
    let nonblock = file.file_flags & crate::process::O_NONBLOCK != 0;
    let written = vfs::write(&mut file.source, file.offset, buf, nonblock) as i64;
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
    let nonblock = file.file_flags & crate::process::O_NONBLOCK != 0;
    let count = vfs::read(&file.source, file.offset, buf, nonblock);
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
    let _guard = MAP_LOCK.lock();
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let base = if process.heap_base == 0 {
        HEAP_BASE
    } else {
        process.heap_base
    };
    let target = addr.as_u64() & !0xfff;
    if !(base..HEAP_LIMIT).contains(&target) {
        return process.heap_top;
    }
    let mut heap_slot = usize::MAX;
    for (index, vma) in process.vmas[..process.vma_count].iter().enumerate() {
        if vma.start == base {
            heap_slot = index;
            break;
        }
    }
    if heap_slot == usize::MAX {
        if process.vma_count == process.vmas.len() {
            return process.heap_top;
        }
        heap_slot = process.vma_count;
        process.vmas[heap_slot] = Vma {
            start: base,
            end: base,
            prot: 3,
            shared: false,
        };
        process.vma_count += 1;
    }
    let heap_end = process.vmas[heap_slot].end;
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
        process.vmas[heap_slot].end = cursor;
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
        process.vmas[heap_slot].end = cursor;
    }
    process.heap_top = process.vmas[heap_slot].end;
    process.heap_top
}

pub static MAP_LOCK: Mutex<()> = Mutex::new(());

pub fn mmap(handle: usize, addr: u64, length: u64, prot: u64, fixed: bool, shared: bool) -> i64 {
    let _guard = MAP_LOCK.lock();
    mmap_locked(handle, addr, length, prot, fixed, shared)
}

fn mmap_locked(handle: usize, addr: u64, length: u64, prot: u64, fixed: bool, shared: bool) -> i64 {
    if length == 0 {
        return -22;
    }
    let pages = (length + 0xfff) & !0xfff;
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut candidate = if addr != 0 {
        let Some(aligned) = addr.checked_add(0xfff) else {
            return -22;
        };
        let hint = aligned & !0xfff;
        match hint.checked_add(pages) {
            Some(end) if end <= MMAP_LIMIT && hint >= MMAP_BASE => hint,
            _ => return -22,
        }
    } else {
        if process.mmap_base == 0 {
            MMAP_BASE
        } else {
            process.mmap_base
        }
    };
    loop {
        let Some(top) = candidate.checked_add(pages) else {
            return -12;
        };
        if top > MMAP_LIMIT {
            return -12;
        }
        let mut overlap = false;
        for vma in process.vmas[..process.vma_count].iter() {
            if candidate < vma.end && vma.start < top {
                if fixed {
                    return -12;
                }
                let Some(next) = vma.end.checked_add(0xfff) else {
                    return -12;
                };
                candidate = next & !0xfff;
                overlap = true;
                break;
            }
        }
        if !overlap {
            break;
        }
    }
    if fixed {
        munmap_locked(handle, candidate, pages);
    }
    if process.vma_count == process.vmas.len() {
        return -12;
    }
    let vma = Vma {
        start: candidate,
        end: candidate + pages,
        prot: (prot & 7) as u8,
        shared,
    };
    if !map_vma(&mut process.space, &vma) {
        return -12;
    }
    process.vmas[process.vma_count] = vma;
    process.vma_count += 1;
    candidate as i64
}

fn map_vma(space: &mut AddressSpace, vma: &Vma) -> bool {
    let flags = vma_flags(vma.prot);
    let mut cursor = vma.start;
    while cursor < vma.end {
        let Some(frame) = frame::alloc() else {
            return false;
        };
        space.map_user_page(VirtAddr::new(cursor), frame, flags);
        let zero = paging::phys_to_virt(frame.start_address());
        unsafe { core::ptr::write_bytes(zero.as_u64() as *mut u8, 0, 0x1000) };
        cursor += 0x1000;
    }
    true
}

fn vma_flags(prot: u8) -> PageTableFlags {
    let mut flags = PageTableFlags::PRESENT | PageTableFlags::NO_EXECUTE;
    if prot != 0 {
        flags |= PageTableFlags::USER_ACCESSIBLE;
    }
    if prot & 2 != 0 {
        flags |= PageTableFlags::WRITABLE;
    }
    if prot & 4 != 0 {
        flags &= !PageTableFlags::NO_EXECUTE;
    }
    flags
}

pub fn relax_parent_flags(virt: u64, flags: PageTableFlags) {
    let hhdm = paging::hhdm_offset();
    unsafe {
        let cr3 = x86_64::registers::control::Cr3::read()
            .0
            .start_address()
            .as_u64();
        let mut table = (hhdm + cr3) as *mut u64;
        for level in 0..3u64 {
            let shift = 39 - level * 9;
            let index = ((virt >> shift) & 0x1ff) as usize;
            let slot = table.add(index);
            let mut entry = *slot;
            if entry & 1 == 0 {
                return;
            }
            entry |= PageTableFlags::PRESENT.bits();
            if flags.contains(PageTableFlags::USER_ACCESSIBLE) {
                entry |= PageTableFlags::USER_ACCESSIBLE.bits();
            }
            if flags.contains(PageTableFlags::WRITABLE) {
                entry |= PageTableFlags::WRITABLE.bits();
            }
            if !flags.contains(PageTableFlags::NO_EXECUTE) {
                entry &= !PageTableFlags::NO_EXECUTE.bits();
            }
            *slot = entry;
            table = (hhdm + (entry & 0x000f_ffff_ffff_f000)) as *mut u64;
        }
    }
}

pub fn mprotect(handle: usize, addr: u64, length: u64, prot: u64) -> i64 {
    let _guard = MAP_LOCK.lock();
    if length == 0 || addr % 0x1000 != 0 {
        return -22;
    }
    let pages = (length + 0xfff) & !0xfff;
    let end = addr + pages;
    let process = unsafe { &mut *PROCESSES[handle].0.get() };
    let mut covered = false;
    let mut mapper = process.space.mapper().expect("mprotect mapper");
    for vma in process.vmas[..process.vma_count].iter() {
        if addr >= vma.start && end <= vma.end {
            covered = true;
            break;
        }
    }
    if !covered {
        return -12;
    }
    let mut cursor = addr;
    while cursor < end {
        let page =
            x86_64::structures::paging::Page::<Size4KiB>::containing_address(VirtAddr::new(cursor));
        unsafe {
            if let Ok(flush) = mapper.update_flags(page, vma_flags((prot & 7) as u8)) {
                flush.flush();
                relax_parent_flags(cursor, vma_flags((prot & 7) as u8));
            }
        }
        cursor += 0x1000;
    }
    for index in 0..process.vma_count {
        if process.vmas[index].start <= addr && end <= process.vmas[index].end {
            process.vmas[index].prot = (prot & 7) as u8;
            break;
        }
    }
    0
}

pub fn munmap(handle: usize, addr: u64, length: u64) -> i64 {
    let _guard = MAP_LOCK.lock();
    munmap_locked(handle, addr, length)
}

fn munmap_locked(handle: usize, addr: u64, length: u64) -> i64 {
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
            let mut freed_pages = 0u64;
            while cursor < end {
                let page =
                    x86_64::structures::paging::Page::containing_address(VirtAddr::new(cursor));
                if let Ok((freed, flush)) = mapper.unmap(page) {
                    flush.flush();
                    frame::free(freed);
                    freed_pages += 1;
                }
                cursor += 0x1000;
            }
            log::info!(
                "munmap proc {} {:#x} len {:#x} pages {}",
                handle,
                addr,
                pages,
                freed_pages
            );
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
