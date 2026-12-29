use core::arch::asm;
use core::cell::UnsafeCell;

use alloc::alloc::{Layout, alloc, dealloc};
use log::info;
use x86_64::instructions::interrupts;

use crate::arch::time;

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

struct Task {
    rsp: u64,
    stack: *mut u8,
    finished: bool,
}

struct Slots {
    tasks: [Option<Task>; MAX_TASKS],
    current: usize,
}

struct SlotsCell(UnsafeCell<Slots>);

unsafe impl Sync for SlotsCell {}

static SLOTS: SlotsCell = SlotsCell(UnsafeCell::new(Slots {
    tasks: [const { None }; MAX_TASKS],
    current: 0,
}));

pub fn init() {
    interrupts::without_interrupts(|| unsafe {
        let slots = &mut *SLOTS.0.get();
        slots.tasks[0] = Some(Task {
            rsp: 0,
            stack: core::ptr::null_mut(),
            finished: false,
        });
        slots.current = 0;
    });
}

pub fn spawn(entry: fn() -> !) -> bool {
    interrupts::without_interrupts(|| unsafe {
        let slots = &mut *SLOTS.0.get();
        let Some(index) = (1..MAX_TASKS).find(|&i| slots.tasks[i].is_none()) else {
            return false;
        };
        let layout = Layout::from_size_align(STACK_SIZE, 16).expect("stack layout");
        let stack = alloc(layout);
        let rsp = build_stack(entry, stack.add(STACK_SIZE));
        slots.tasks[index] = Some(Task {
            rsp,
            stack,
            finished: false,
        });
        info!("task {} spawned", index);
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

unsafe fn reap_finished(slots: &mut Slots) {
    for index in 0..MAX_TASKS {
        let slot = &mut slots.tasks[index];
        if index != slots.current
            && let Some(task) = slot
            && task.finished
        {
            let layout = Layout::from_size_align(STACK_SIZE, 16).expect("stack layout");
            unsafe { dealloc(task.stack, layout) };
            *slot = None;
        }
    }
}

fn pick_next(slots: &Slots) -> Option<usize> {
    let cur = slots.current;
    for step in 1..MAX_TASKS {
        let index = (cur + step) % MAX_TASKS;
        if slots.tasks[index]
            .as_ref()
            .is_some_and(|task| !task.finished)
        {
            return Some(index);
        }
    }
    None
}

pub fn schedule() {
    interrupts::without_interrupts(|| unsafe {
        let slots = &mut *SLOTS.0.get();
        reap_finished(slots);
        let ready = slots
            .tasks
            .iter()
            .filter(|task| task.as_ref().is_some_and(|task| !task.finished))
            .count();
        if ready <= 1 {
            return;
        }
        let prev = slots.current;
        let Some(next) = pick_next(slots) else {
            return;
        };
        slots.current = next;
        let base = slots.tasks.as_mut_ptr();
        let prev_rsp = &mut (*base.add(prev)).as_mut().expect("current task").rsp;
        let next_rsp = (*base.add(next)).as_ref().expect("next task").rsp;
        _switch_stacks(prev_rsp, next_rsp);
    });
}

pub fn finish() -> ! {
    interrupts::without_interrupts(|| unsafe {
        let slots = &mut *SLOTS.0.get();
        if let Some(task) = slots.tasks[slots.current].as_mut() {
            task.finished = true;
        }
    });
    schedule();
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
        info!("worker {} step {}", id, step);
    }
    info!("worker {} done", id);
    finish()
}
