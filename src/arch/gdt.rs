use alloc::alloc::{Layout, alloc};
use alloc::boxed::Box;
use core::cell::UnsafeCell;

use x86_64::VirtAddr;
use x86_64::instructions::segmentation::{CS, DS, ES, SS};
use x86_64::instructions::tables::load_tss;
use x86_64::registers::segmentation::Segment;
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable, SegmentSelector};
use x86_64::structures::tss::TaskStateSegment;

use crate::arch::percpu::{self, MAX_CPUS};

pub const DOUBLE_FAULT_IST_INDEX: u16 = 0;
pub const STACK_SIZE: usize = 65536;

#[derive(Debug, Clone, Copy)]
pub struct Selectors {
    pub kernel_code: SegmentSelector,
    pub kernel_data: SegmentSelector,
    pub user_code: SegmentSelector,
    pub user_data: SegmentSelector,
    pub tss: SegmentSelector,
}

struct LocalGdt {
    table: &'static GlobalDescriptorTable,
    selectors: Selectors,
    tss: &'static mut TaskStateSegment,
}

struct Cell(UnsafeCell<Option<LocalGdt>>);

unsafe impl Sync for Cell {}

static LOCALS: [Cell; MAX_CPUS] = [const { Cell(UnsafeCell::new(None)) }; MAX_CPUS];

pub fn init(cpu: usize) {
    load_local(cpu);
}

pub fn load_local(cpu: usize) {
    unsafe {
        let slot = &mut *LOCALS[cpu].0.get();
        if slot.is_none() {
            *slot = Some(build(cpu));
        }
        let gdt = slot.as_ref().expect("gdt built");
        gdt.table.load();
        load_tss(gdt.selectors.tss);
        CS::set_reg(gdt.selectors.kernel_code);
        SS::set_reg(gdt.selectors.kernel_data);
        DS::set_reg(gdt.selectors.kernel_data);
        ES::set_reg(gdt.selectors.kernel_data);
    }
}

pub fn selectors(cpu: usize) -> Selectors {
    unsafe {
        let slot = &mut *LOCALS[cpu].0.get();
        let gdt = slot.as_ref().expect("gdt not initialized");
        gdt.selectors
    }
}

pub fn set_kernel_rsp(cpu: usize, rsp: u64) {
    unsafe {
        let slot = &mut *LOCALS[cpu].0.get();
        let gdt = slot.as_mut().expect("gdt not initialized");
        gdt.tss.privilege_stack_table[0] = VirtAddr::new(rsp);
    }
}

fn build(cpu: usize) -> LocalGdt {
    unsafe {
        let df_stack = alloc(Layout::from_size_align(STACK_SIZE, 16).expect("df stack layout"));
        let tss: &'static mut TaskStateSegment = Box::leak(Box::new(TaskStateSegment::new()));
        tss.interrupt_stack_table[DOUBLE_FAULT_IST_INDEX as usize] =
            VirtAddr::from_ptr(df_stack.add(STACK_SIZE) as *const u8);
        tss.privilege_stack_table[0] = VirtAddr::new(percpu::by_cpu(cpu).kernel_rsp);

        let mut table = GlobalDescriptorTable::new();
        let kernel_code = table.append(Descriptor::kernel_code_segment());
        let kernel_data = table.append(Descriptor::kernel_data_segment());
        let user_data = table.append(Descriptor::user_data_segment());
        let user_code = table.append(Descriptor::user_code_segment());
        let tss_selector = table.append(Descriptor::tss_segment_unchecked(
            tss as *const TaskStateSegment,
        ));
        let table: &'static GlobalDescriptorTable = Box::leak(Box::new(table));
        let selectors = Selectors {
            kernel_code,
            kernel_data,
            user_code,
            user_data,
            tss: tss_selector,
        };

        debug_assert_eq!(selectors.kernel_code.0, 0x08);
        debug_assert_eq!(selectors.kernel_data.0, 0x10);
        debug_assert_eq!(selectors.user_data.0, 0x18);
        debug_assert_eq!(selectors.user_code.0, 0x20);
        LocalGdt {
            table,
            selectors,
            tss,
        }
    }
}
