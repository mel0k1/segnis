use core::arch::asm;

use alloc::alloc::{Layout, alloc, dealloc};
use log::info;
use x86_64::instructions::interrupts;

use crate::arch::{percpu, time};

const MAX_TASKS: usize = 8;
const STACK_SIZE: usize = 32 * 1024;

core::arch::global_asm!(
    ".globl _switch_stacks",
    "_switch_stacks:",
    "push rbp",
    "push rbx",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "mov qword ptr [rdi], rsp",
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
    "sti",
    "jmp r12",
);

unsafe extern "C" {
    fn _switch_stacks(prev_rsp: *mut u64, next_rsp: u64);
    fn _task_trampoline();
}

pub(crate) struct Task {
    rsp: u64,
    stack: *mut u8,
    finished: bool,
}

pub(crate) struct SchedSlots {
    pub(crate) tasks: [Option<Task>; MAX_TASKS],
    pub(crate) current: usize,
}

impl SchedSlots {
    pub(crate) const fn new() -> Self {
        Self {
            tasks: [const { None }; MAX_TASKS],
            current: 0,
        }
    }

    pub(crate) fn init_main(&mut self) {
        if self.tasks[0].is_none() {
            self.tasks[0] = Some(Task {
                rsp: 0,
                stack: core::ptr::null_mut(),
                finished: false,
            });
        }
        self.current = 0;
    }
}

pub fn spawn_on(cpu: usize, entry: fn() -> !) -> bool {
    interrupts::without_interrupts(|| unsafe {
        let sched = &mut percpu::by_cpu(cpu).sched;
        let Some(index) = (1..MAX_TASKS).find(|&i| sched.tasks[i].is_none()) else {
            return false;
        };
        let layout = Layout::from_size_align(STACK_SIZE, 16).expect("task stack layout");
        let stack = alloc(layout);
        let rsp = build_stack(entry, stack.add(STACK_SIZE));
        sched.tasks[index] = Some(Task {
            rsp,
            stack,
            finished: false,
        });
        info!("cpu {} task {} spawned", cpu, index);
        true
    })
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

fn pick_next(sched: &SchedSlots) -> Option<usize> {
    let cur = sched.current;
    for step in 1..MAX_TASKS {
        let index = (cur + step) % MAX_TASKS;
        if sched.tasks[index]
            .as_ref()
            .is_some_and(|task| !task.finished)
        {
            return Some(index);
        }
    }
    None
}

unsafe fn reap_finished(sched: &mut SchedSlots) {
    for index in 0..MAX_TASKS {
        let slot = &mut sched.tasks[index];
        if index != sched.current
            && let Some(task) = slot
            && task.finished
        {
            let layout = Layout::from_size_align(STACK_SIZE, 16).expect("task stack layout");
            unsafe { dealloc(task.stack, layout) };
            *slot = None;
        }
    }
}

pub fn schedule() {
    interrupts::without_interrupts(|| unsafe {
        let sched = &mut percpu::current().sched;
        reap_finished(sched);
        let prev = sched.current;
        let Some(next) = pick_next(sched) else {
            return;
        };
        sched.current = next;
        let base = sched.tasks.as_mut_ptr();
        let prev_rsp = &mut (*base.add(prev)).as_mut().expect("current task").rsp;
        let next_rsp = (*base.add(next)).as_ref().expect("next task").rsp;
        _switch_stacks(prev_rsp, next_rsp);
    });
}

pub fn finish() -> ! {
    interrupts::without_interrupts(|| {
        let sched = &mut percpu::current().sched;
        if let Some(task) = sched.tasks[sched.current].as_mut() {
            task.finished = true;
        }
    });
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

pub fn worker_a() -> ! {
    worker(1)
}

pub fn worker_b() -> ! {
    worker(2)
}

fn worker(id: usize) -> ! {
    for step in 1..=3 {
        time::sleep_ticks(2);
        info!("cpu 0 worker {} step {}", id, step);
    }
    info!("cpu 0 worker {} done", id);
    finish()
}

pub fn ap_worker() -> ! {
    let cpu = percpu::current().id;
    for step in 1..=2 {
        time::sleep_ticks(2);
        info!("cpu {} worker step {}", cpu, step);
    }
    info!("cpu {} worker done", cpu);
    finish()
}
