use core::arch::asm;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicUsize, Ordering};

use alloc::alloc::{Layout, alloc, dealloc};
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use log::info;
use spin::Mutex;
use x86_64::VirtAddr;
use x86_64::instructions::interrupts;
use x86_64::structures::paging::Translate;

use crate::arch::{gdt, lapic, percpu, time};
use crate::process;

const MAX_TASKS: usize = 64;
const STACK_SIZE: usize = 32 * 1024;
const NO_TASK: u64 = u64::MAX;

core::arch::global_asm!(
    ".globl _fork_entry",
    "_fork_entry:",
    "mov rdi, rax",
    "sub rsp, 8",
    "call fork_start",
    "add rsp, 8",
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
    ".globl _switch_stacks",
    "_switch_stacks:",
    "push rbp",
    "push rbx",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "mov qword ptr [rdi], rsp",
    "mov rax, rdx",
    "mov rsp, rsi",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbx",
    "pop rbp",
    "ret",
    ".globl _task_trampoline",
    "_task_trampoline:",
    "mov rdi, rax",
    "mov rsi, r12",
    "call task_start",
);

unsafe extern "C" {
    fn _switch_stacks(prev_slot: *mut u64, next_rsp: u64, prev_handle: u64) -> u64;
    fn _task_trampoline();
    fn _fork_entry();
}

#[derive(Clone)]
pub struct ForkFrame {
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
}

impl ForkFrame {
    pub fn from_frame(frame: *mut u64) -> Self {
        unsafe {
            let read = |index: usize| frame.add(index).read();
            Self {
                r15: read(0),
                r14: read(1),
                r13: read(2),
                r12: read(3),
                rbp: read(4),
                rbx: read(5),
                r10: read(6),
                r9: read(7),
                r8: read(8),
                rdi: read(9),
                rsi: read(10),
                rdx: read(11),
                rcx: read(13),
                rip: read(14),
                cs: read(15),
                rflags: read(16),
                rsp: read(17),
                ss: read(18),
            }
        }
    }
}

struct Task {
    rsp: u64,
    stack: *mut u8,
    finished: bool,
    blocked: bool,
    sched_state: u8,
    user_rip: u64,
    user_rsp: u64,
    process: usize,
    thread: bool,
    clear_tid: u64,
    fs_base: u64,
}

struct PoolCell(UnsafeCell<[Option<Task>; MAX_TASKS]>);

unsafe impl Sync for PoolCell {}

static POOL: PoolCell = PoolCell(UnsafeCell::new([const { None }; MAX_TASKS]));
static POOL_LOCK: Mutex<()> = Mutex::new(());
static ROUND_ROBIN: AtomicUsize = AtomicUsize::new(0);
static IDLE_HANDLES: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

fn idle_handle_of(cpu: usize) -> Option<usize> {
    IDLE_HANDLES
        .lock()
        .iter()
        .find(|(entry_cpu, _)| *entry_cpu == cpu)
        .map(|(_, handle)| *handle)
}

pub fn spawn_idle(cpu: usize) -> bool {
    let Some(handle) = alloc_handle(idle_entry, 0, 0, process::KERNEL_PROCESS) else {
        return false;
    };
    IDLE_HANDLES.lock().push((cpu, handle));
    true
}

#[allow(dead_code)]
pub fn current_task_stack() -> Option<usize> {
    let me = percpu::current().sched.running?;
    Some(unsafe { task_ref(me).stack } as usize)
}

#[allow(dead_code)]
pub fn task_is_thread(handle: usize) -> bool {
    unsafe { task_ref(handle).thread }
}

pub fn current_is_thread() -> bool {
    let me = percpu::current().sched.running.expect("thread check");
    unsafe { task_ref(me).thread }
}

pub fn task_clear_tid(handle: usize) -> u64 {
    unsafe { task_ref(handle).clear_tid }
}

pub fn task_sigsegv_handler(handle: usize) -> (u64, u64) {
    let entry = crate::process::sigaction_get(handle, 11);
    (entry.handler, entry.restorer)
}

pub fn task_set_signal_death(handle: usize, sig: u8) {
    crate::process::set_signal_death(handle, sig);
}

pub fn task_set_clear_tid(handle: usize, ptr: u64) {
    unsafe { task_mut(handle).clear_tid = ptr };
}

pub fn task_fs_base(handle: usize) -> u64 {
    unsafe { task_ref(handle).fs_base }
}

pub fn task_set_fs_base(handle: usize, base: u64) {
    unsafe { task_mut(handle).fs_base = base };
}

pub fn thread_exit_current() -> ! {
    let handle = percpu::current().sched.running.expect("thread exit handle");
    let clear = task_clear_tid(handle);
    if clear != 0 {
        let proc_handle = unsafe { task_ref(handle).process };
        let space = process::space_of(proc_handle);
        let mapper = space.mapper().expect("clear tid mapper");
        if (0x1000..0x8000_0000_0000).contains(&clear)
            && let Some(physical) = mapper.translate_addr(VirtAddr::new(clear))
        {
            let target = (crate::mem::paging::phys_to_virt(physical)).as_u64() as *mut u32;
            unsafe { target.write_volatile(0) };
        }
    }
    unsafe { task_mut(handle).finished = true };
    DEFERRED.lock().retain(|parked| *parked != handle);
    schedule();
    loop {
        unsafe { asm!("hlt") }
    }
}

pub fn idle_entry() -> ! {
    interrupts::enable();
    loop {
        unsafe { core::arch::asm!("hlt") };
        schedule();
    }
}

pub struct ReadyQueue {
    inner: Mutex<VecDeque<usize>>,
}

impl ReadyQueue {
    pub const fn new() -> Self {
        Self {
            inner: Mutex::new(VecDeque::new()),
        }
    }

    pub fn push(&self, handle: usize) {
        self.inner.lock().push_back(handle);
    }

    pub fn pop(&self) -> Option<usize> {
        self.inner.lock().pop_front()
    }
}

unsafe fn task_ref(handle: usize) -> &'static Task {
    unsafe {
        let base = POOL.0.get() as *mut Option<Task>;
        (*base.add(handle)).as_ref().expect("task missing")
    }
}

unsafe fn task_mut(handle: usize) -> &'static mut Task {
    unsafe {
        let base = POOL.0.get() as *mut Option<Task>;
        (*base.add(handle)).as_mut().expect("task missing")
    }
}

const SCHED_IDLE_STATE: u8 = 0;
const SCHED_QUEUED: u8 = 1;
const SCHED_CLAIMED: u8 = 2;

fn pop_ready() -> Option<usize> {
    let own = percpu::current().ready.pop();
    if let Some(handle) = own {
        if !claim_popped(handle) {
            return pop_ready();
        }
        if unsafe { task_ref(handle).finished } {
            return pop_ready();
        }
        return Some(handle);
    }
    let online = percpu::online_cpus();
    let own_id = percpu::current().id;
    for step in 1..=online {
        let victim = (own_id + step) % online;
        if victim == own_id {
            continue;
        }
        if let Some(handle) = percpu::by_cpu(victim).ready.pop() {
            if !claim_popped(handle) {
                return pop_ready();
            }
            if unsafe { task_ref(handle).finished } {
                return pop_ready();
            }
            return Some(handle);
        }
    }
    idle_handle_of(own_id)
}

fn claim_popped(handle: usize) -> bool {
    let _guard = POOL_LOCK.lock();
    unsafe {
        let base = POOL.0.get() as *mut Option<Task>;
        match (*base.add(handle)).as_mut() {
            Some(task) => {
                if task.sched_state == SCHED_CLAIMED {
                    task.sched_state = SCHED_IDLE_STATE;
                    return false;
                }
                task.sched_state = SCHED_IDLE_STATE;
                true
            }
            None => false,
        }
    }
}

fn select_cpu() -> usize {
    let online = percpu::online_cpus();
    if online == 0 {
        0
    } else {
        ROUND_ROBIN.fetch_add(1, Ordering::Relaxed) % online
    }
}

pub fn push_ready(handle: usize) {
    let cpu = select_cpu();
    {
        let _guard = POOL_LOCK.lock();
        unsafe {
            let base = POOL.0.get() as *mut Option<Task>;
            match (*base.add(handle)).as_mut() {
                Some(task) => {
                    if task.sched_state != SCHED_IDLE_STATE {
                        return;
                    }
                    task.sched_state = SCHED_QUEUED;
                }
                None => return,
            }
        }
    }
    percpu::by_cpu(cpu).ready.push(handle);
}

unsafe fn free_finished(handle: usize) {
    unsafe {
        let task = {
            let _guard = POOL_LOCK.lock();
            let base = POOL.0.get() as *mut Option<Task>;
            (*base.add(handle)).take().expect("finished task missing")
        };
        let layout = Layout::from_size_align(STACK_SIZE, 16).expect("task stack layout");
        dealloc(task.stack, layout);
    }
}

fn alloc_handle(entry: fn() -> !, user_rip: u64, user_rsp: u64, process: usize) -> Option<usize> {
    interrupts::without_interrupts(|| {
        let _guard = POOL_LOCK.lock();
        unsafe {
            let base = POOL.0.get() as *mut Option<Task>;
            let handle = (0..MAX_TASKS).find(|&i| (*base.add(i)).is_none())?;
            let layout = Layout::from_size_align(STACK_SIZE, 16).expect("task stack layout");
            let stack = alloc(layout);
            let rsp = build_stack(entry, stack.add(STACK_SIZE));
            *base.add(handle) = Some(Task {
                rsp,
                stack,
                finished: false,
                blocked: false,
                sched_state: 0,
                user_rip,
                user_rsp,
                process,
                thread: false,
                clear_tid: 0,
                fs_base: process::fs_base_of(process),
            });
            Some(handle)
        }
    })
}

pub fn init() {
    let _guard = POOL_LOCK.lock();
    unsafe {
        let base = POOL.0.get() as *mut Option<Task>;
        *base.add(0) = Some(Task {
            rsp: 0,
            stack: core::ptr::null_mut(),
            finished: false,
            blocked: false,
            sched_state: 0,
            user_rip: 0,
            user_rsp: 0,
            process: process::KERNEL_PROCESS,
            thread: false,
            clear_tid: 0,
            fs_base: 0,
        });
    }
    percpu::by_cpu(0).sched.running = Some(0);
}

fn launch(handle: usize) -> bool {
    push_ready(handle);
    let online = percpu::online_cpus();
    let cpu = if online == 0 {
        0
    } else {
        ROUND_ROBIN.fetch_add(1, Ordering::Relaxed) % online
    };
    info!("task {} spawned -> cpu {}", handle, cpu);
    let target = percpu::by_cpu(cpu);
    if target.online {
        lapic::send_ipi(target.lapic_id, lapic::RESCHEDULE_VECTOR);
    }
    true
}

pub fn spawn(entry: fn() -> !) -> bool {
    let Some(handle) = alloc_handle(entry, 0, 0, process::KERNEL_PROCESS) else {
        log::error!("task pool exhausted");
        return false;
    };
    launch(handle)
}

pub fn spawn_fork_child(context: &ForkFrame, process: usize) -> bool {
    let Some(handle) = alloc_with_stack(
        |stack_top| unsafe { build_fork_stack(context, stack_top) },
        process,
    ) else {
        log::error!("task pool exhausted for fork");
        return false;
    };
    launch(handle)
}

pub struct ThreadSpawn {
    pub stack: u64,
    pub tls: u64,
    pub set_tls: bool,
    pub ctid: u64,
    pub ptid: u64,
}

pub fn spawn_thread_child(
    context: &ForkFrame,
    process: usize,
    spawn: &ThreadSpawn,
) -> Option<usize> {
    let mut thread_context = context.clone();
    thread_context.rsp = spawn.stack;
    let handle = alloc_with_stack(
        |stack_top| unsafe { build_fork_stack(&thread_context, stack_top) },
        process,
    )?;
    unsafe {
        task_mut(handle).thread = true;
        let clear = if spawn.ctid != 0 {
            spawn.ctid
        } else {
            spawn.ptid
        };
        task_mut(handle).clear_tid = clear;
        if spawn.set_tls {
            task_mut(handle).fs_base = spawn.tls;
        }
    }
    if spawn.ptid != 0 {
        let proc_handle = unsafe { task_ref(handle).process };
        let space = process::space_of(proc_handle);
        let mapper = space.mapper().expect("ptid mapper");
        if spawn.ptid >= 0x1000
            && spawn.ptid < 0x8000_0000_0000
            && let Some(physical) = mapper.translate_addr(VirtAddr::new(spawn.ptid))
        {
            let target = (crate::mem::paging::phys_to_virt(physical)).as_u64() as *mut u32;
            unsafe { target.write_volatile(handle as u32) };
        }
    }
    launch(handle);
    Some(handle)
}

fn alloc_with_stack(build: impl FnOnce(*mut u8) -> u64, process: usize) -> Option<usize> {
    interrupts::without_interrupts(|| {
        let _guard = POOL_LOCK.lock();
        unsafe {
            let base = POOL.0.get() as *mut Option<Task>;
            let handle = (0..MAX_TASKS).find(|&i| (*base.add(i)).is_none())?;
            let layout = Layout::from_size_align(STACK_SIZE, 16).expect("task stack layout");
            let stack = alloc(layout);
            let rsp = build(stack.add(STACK_SIZE));
            *base.add(handle) = Some(Task {
                rsp,
                stack,
                finished: false,
                blocked: false,
                sched_state: 0,
                user_rip: 0,
                user_rsp: 0,
                process,
                thread: false,
                clear_tid: 0,
                fs_base: process::fs_base_of(process),
            });
            Some(handle)
        }
    })
}

unsafe fn build_fork_stack(context: &ForkFrame, top: *mut u8) -> u64 {
    unsafe {
        let fork_entry = _fork_entry as *const () as usize as u64;
        let mut sp = top.cast::<u64>();
        sp = sp.sub(1);
        sp.write(context.ss);
        sp = sp.sub(1);
        sp.write(context.rsp);
        sp = sp.sub(1);
        sp.write(context.rflags);
        sp = sp.sub(1);
        sp.write(context.cs);
        sp = sp.sub(1);
        sp.write(context.rip);
        sp = sp.sub(1);
        sp.write(context.rcx);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(context.rdx);
        sp = sp.sub(1);
        sp.write(context.rsi);
        sp = sp.sub(1);
        sp.write(context.rdi);
        sp = sp.sub(1);
        sp.write(context.r8);
        sp = sp.sub(1);
        sp.write(context.r9);
        sp = sp.sub(1);
        sp.write(context.r10);
        sp = sp.sub(1);
        sp.write(context.rbx);
        sp = sp.sub(1);
        sp.write(context.rbp);
        sp = sp.sub(1);
        sp.write(context.r12);
        sp = sp.sub(1);
        sp.write(context.r13);
        sp = sp.sub(1);
        sp.write(context.r14);
        sp = sp.sub(1);
        sp.write(context.r15);
        sp = sp.sub(1);
        sp.write(fork_entry);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(0);
        sp as u64
    }
}

pub fn spawn_user(user_rip: u64, user_rsp: u64, process: usize) -> bool {
    let Some(handle) = alloc_handle(user_task_entry, user_rip, user_rsp, process) else {
        log::error!("task pool exhausted");
        return false;
    };
    launch(handle)
}

fn build_stack(entry: fn() -> !, top: *mut u8) -> u64 {
    unsafe {
        let entry_addr = entry as *const () as usize as u64;
        let trampoline = _task_trampoline as *const () as usize as u64;
        let mut sp = top.cast::<u64>();
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(trampoline);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(entry_addr);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(0);
        sp = sp.sub(1);
        sp.write(0);
        sp as u64
    }
}

pub fn schedule() {
    interrupts::without_interrupts(|| unsafe {
        let cpu = &mut percpu::current();
        let cur = cpu.sched.running.take();
        if let Some(handle) = cur {
            let base = POOL.0.get() as *mut Option<Task>;
            if (*base.add(handle)).is_none() {
                log::error!("schedule: cur {} slot empty", handle);
                cpu.sched.running = cur;
                return;
            }
        }
        let next = match pop_ready() {
            Some(next) => next,
            None => {
                cpu.sched.running = cur;
                return;
            }
        };
        if Some(next) == cur {
            cpu.sched.running = cur;
            return;
        }
        let next_rsp_check = task_ref(next).rsp;
        if next_rsp_check == 0 || (0x8017_9000..0x801c_4000).contains(&next_rsp_check) {
            log::error!(
                "schedule: task {} suspicious rsp {:#x} (finished {} blocked {})",
                next,
                next_rsp_check,
                task_ref(next).finished,
                task_ref(next).blocked
            );
            cpu.sched.running = cur;
            return;
        }
        let next_process = task_ref(next).process;
        let next_fs = task_fs_base(next);
        process::activate(next_process);
        x86_64::registers::model_specific::FsBase::write(VirtAddr::new(next_fs));
        cpu.process = next_process;
        let next_rsp = task_ref(next).rsp;
        let next_stack = task_ref(next).stack;
        cpu.task_rsp = if next_stack.is_null() {
            cpu.kernel_rsp
        } else {
            next_stack as u64 + STACK_SIZE as u64
        };
        if !next_stack.is_null() {
            gdt::set_kernel_rsp(percpu::current().id, next_stack as u64 + STACK_SIZE as u64);
        }
        let prev_handle = cur.unwrap_or(NO_TASK as usize);
        let prev_slot: *mut u64 = match cur {
            Some(handle) => &mut task_mut(handle).rsp,
            None => &mut cpu.sched.orphan_rsp,
        };
        if let Some(handle) = cur {
            let _guard = POOL_LOCK.lock();
            if task_ref(handle).blocked {
                task_mut(handle).sched_state = SCHED_CLAIMED;
            }
        }
        cpu.sched.running = Some(next);
        if next_rsp == 0 {
            log::error!("schedule: task {} null rsp", next);
        }
        let last = _switch_stacks(prev_slot, next_rsp, prev_handle as u64);
        finish_switch(last);
    });
}

unsafe fn finish_switch(last: u64) {
    unsafe {
        if last == NO_TASK {
            return;
        }
        let handle = last as usize;
        if task_ref(handle).finished {
            free_finished(handle);
            return;
        }
        let requeue = {
            let _guard = POOL_LOCK.lock();
            let task = task_mut(handle);
            task.sched_state = SCHED_IDLE_STATE;
            !task.blocked && !idle_handle_of_exists(handle)
        };
        if requeue {
            push_ready(handle);
        }
    }
}

fn idle_handle_of_exists(handle: usize) -> bool {
    IDLE_HANDLES.lock().iter().any(|(_, idle)| *idle == handle)
}

#[allow(dead_code)]
pub struct WaitQueue {
    inner: Mutex<Vec<usize>>,
}

#[allow(dead_code)]
impl WaitQueue {
    pub const fn new() -> Self {
        Self {
            inner: Mutex::new(Vec::new()),
        }
    }
}

#[allow(dead_code)]
static TIMED: Mutex<Vec<(&'static WaitQueue, usize, u64)>> = Mutex::new(Vec::new());

#[allow(dead_code)]
pub fn begin_park(queue: &'static WaitQueue) -> usize {
    interrupts::without_interrupts(|| {
        let me = percpu::current().sched.running.expect("wait without task");
        unsafe { task_mut(me).blocked = true };
        queue.inner.lock().push(me);
        me
    })
}

#[allow(dead_code)]
pub fn park_timeout(queue: &'static WaitQueue, me: usize, ticks_limit: u64) {
    interrupts::without_interrupts(|| {
        TIMED.lock().push((queue, me, time::ticks() + ticks_limit));
    });
    schedule();
}

static DEFERRED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

pub fn current_handle() -> usize {
    percpu::current().sched.running.expect("task handle")
}

pub fn set_blocked(handle: usize, blocked: bool) {
    unsafe { task_mut(handle).blocked = blocked };
}

pub fn park_current() {
    schedule();
    interrupts::enable();
}

pub fn wake_task(handle: usize) {
    let mut deferred = DEFERRED.lock();
    if !deferred.contains(&handle) {
        deferred.push(handle);
    }
}

pub fn drain_deferred() {
    let due: Vec<usize> = DEFERRED.lock().drain(..).collect();
    for handle in due {
        let (finished, blocked) = unsafe {
            let base = POOL.0.get() as *mut Option<Task>;
            match (*base.add(handle)).as_ref() {
                Some(task) => (task.finished, task.blocked),
                None => continue,
            }
        };
        if finished {
            continue;
        }
        if blocked {
            let queued = {
                let _guard = POOL_LOCK.lock();
                unsafe {
                    let base = POOL.0.get() as *mut Option<Task>;
                    match (*base.add(handle)).as_mut() {
                        Some(task) => {
                            task.blocked = false;
                            if task.sched_state != SCHED_IDLE_STATE {
                                false
                            } else {
                                task.sched_state = SCHED_QUEUED;
                                true
                            }
                        }
                        None => false,
                    }
                }
            };
            if queued {
                percpu::by_cpu(select_cpu()).ready.push(handle);
            }
        } else {
            DEFERRED.lock().push(handle);
        }
    }
}

#[allow(dead_code)]
pub fn wait_on(queue: &'static WaitQueue) {
    interrupts::without_interrupts(|| {
        let me = percpu::current().sched.running.expect("wait without task");
        unsafe { task_mut(me).blocked = true };
        queue.inner.lock().push(me);
    });
    schedule();
}

#[allow(dead_code)]
pub fn wait_on_timeout(queue: &'static WaitQueue, ticks_limit: u64) {
    let me = begin_park(queue);
    park_timeout(queue, me, ticks_limit);
}

#[allow(dead_code)]
pub fn wake_timed() {
    let now = time::ticks();
    let due: Vec<(&'static WaitQueue, usize)> = interrupts::without_interrupts(|| {
        let mut timed = TIMED.lock();
        let mut due = Vec::new();
        timed.retain(|entry: &(&'static WaitQueue, usize, u64)| {
            if now >= entry.2 {
                due.push((entry.0, entry.1));
                false
            } else {
                true
            }
        });
        due
    });
    for (queue, _) in due {
        wake_queue(queue);
    }
}

fn is_current_on_any_cpu(handle: usize) -> bool {
    let online = percpu::online_cpus();
    for cpu in 0..online {
        if percpu::by_cpu(cpu).sched.running == Some(handle) {
            return true;
        }
    }
    false
}

#[allow(dead_code)]
pub fn wake_queue(queue: &'static WaitQueue) {
    let mut woken: Vec<usize> = Vec::new();
    let mut keep: Vec<usize> = Vec::new();
    interrupts::without_interrupts(|| {
        for handle in queue.inner.lock().drain(..) {
            if unsafe { task_ref(handle).blocked } && !is_current_on_any_cpu(handle) {
                unsafe { task_mut(handle).blocked = false };
                woken.push(handle);
            } else {
                keep.push(handle);
            }
        }
        *queue.inner.lock() = keep.into_iter().collect();
    });
    for handle in woken {
        push_ready(handle);
    }
}

pub fn finish() -> ! {
    let handle = percpu::current()
        .sched
        .running
        .expect("running task handle");
    unsafe { task_mut(handle).finished = true };
    schedule();
    loop {
        unsafe { asm!("hlt") }
    }
}

pub fn idle() -> ! {
    interrupts::enable();
    loop {
        unsafe { asm!("hlt") }
    }
}

#[unsafe(no_mangle)]
extern "C" fn task_start(last: u64, entry: usize) -> ! {
    unsafe { finish_switch(last) };
    interrupts::enable();
    let entry: fn() -> ! = unsafe { core::mem::transmute(entry) };
    entry()
}

#[unsafe(no_mangle)]
extern "C" fn fork_start(last: u64) {
    unsafe { finish_switch(last) };
}

fn user_task_entry() -> ! {
    let handle = percpu::current().sched.running.expect("user task handle");
    let (rip, rsp) = unsafe {
        let task = task_ref(handle);
        (task.user_rip, task.user_rsp)
    };
    unsafe {
        core::arch::asm!(
            "push {ss}",
            "push {rsp}",
            "push {flags}",
            "push {cs}",
            "push {rip}",
            "iretq",
            ss = in(reg) (0x18u64 | 3),
            rsp = in(reg) rsp,
            flags = in(reg) 0x202u64,
            cs = in(reg) (0x20u64 | 3),
            rip = in(reg) rip,
            options(noreturn)
        );
    }
}

pub fn exit_current(code: u64) -> ! {
    info!("user exit {}", code);
    let handle = percpu::current().sched.running.expect("exit task handle");
    unsafe { task_mut(handle).finished = true };
    TIMED.lock().retain(|(_, parked, _)| *parked != handle);
    DEFERRED.lock().retain(|parked| *parked != handle);
    loop {
        schedule();
        unsafe { asm!("sti", "hlt") }
    }
}

pub fn current_process() -> usize {
    let handle = percpu::current().sched.running;
    match handle {
        Some(handle) => unsafe { task_ref(handle).process },
        None => process::KERNEL_PROCESS,
    }
}

pub fn worker_entry() -> ! {
    let handle = percpu::current().sched.running.expect("worker handle");
    interrupts::enable();
    for step in 1..=3 {
        time::sleep_ticks(2);
        info!("cpu {} task {} step {}", percpu::current().id, handle, step);
    }
    info!("cpu {} task {} done", percpu::current().id, handle);
    finish()
}
