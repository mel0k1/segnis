use core::cell::UnsafeCell;

use alloc::alloc::{Layout, alloc};
use x86_64::VirtAddr;
use x86_64::registers::model_specific::KernelGsBase;

pub const MAX_CPUS: usize = 8;
const KERNEL_STACK_SIZE: usize = 65536;

pub struct SchedSlots {
    pub running: Option<usize>,
    pub orphan_rsp: u64,
}

impl SchedSlots {
    pub const fn new() -> Self {
        Self {
            running: None,
            orphan_rsp: 0,
        }
    }
}

#[repr(C)]
pub struct PerCpu {
    pub user_rsp: u64,
    pub kernel_rsp: u64,
    pub task_rsp: u64,
    pub id: usize,
    pub lapic_id: u32,
    pub online: bool,
    pub process: usize,
    pub sched: SchedSlots,
    pub ready: super::super::task::ReadyQueue,
    pub kernel_stack: *mut u8,
}

impl PerCpu {
    const fn empty() -> Self {
        Self {
            user_rsp: 0,
            kernel_rsp: 0,
            task_rsp: 0,
            id: 0,
            lapic_id: 0,
            online: false,
            process: 0,
            sched: SchedSlots::new(),
            ready: super::super::task::ReadyQueue::new(),
            kernel_stack: core::ptr::null_mut(),
        }
    }
}

struct Cell(UnsafeCell<PerCpu>);

unsafe impl Sync for Cell {}

static CPUS: [Cell; MAX_CPUS] = [const { Cell(UnsafeCell::new(PerCpu::empty())) }; MAX_CPUS];

pub fn setup(cpu: usize, lapic_id: u32) -> bool {
    let percpu = by_cpu(cpu);
    if !percpu.kernel_stack.is_null() {
        return false;
    }
    let layout = Layout::from_size_align(KERNEL_STACK_SIZE, 16).expect("kernel stack layout");
    let stack = unsafe { alloc(layout) };
    let percpu = by_cpu(cpu);
    percpu.kernel_stack = stack;
    percpu.kernel_rsp = unsafe { stack.add(KERNEL_STACK_SIZE) } as u64;
    percpu.task_rsp = percpu.kernel_rsp;
    percpu.id = cpu;
    percpu.lapic_id = lapic_id;
    true
}

pub fn by_cpu(cpu: usize) -> &'static mut PerCpu {
    unsafe { &mut *CPUS[cpu].0.get() }
}

pub fn current() -> &'static mut PerCpu {
    let base = KernelGsBase::read().as_u64();
    unsafe { &mut *(base as *mut PerCpu) }
}

pub fn init_local(cpu: usize) {
    KernelGsBase::write(VirtAddr::from_ptr(by_cpu(cpu) as *const PerCpu));
}

pub fn online_cpus() -> usize {
    unsafe {
        let base = CPUS[0].0.get() as *const PerCpu;
        (0..MAX_CPUS).filter(|&i| (*base.add(i)).online).count()
    }
}
