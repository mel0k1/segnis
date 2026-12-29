use spin::once::Once;
use x86_64::instructions::segmentation::{CS, DS, ES, SS};
use x86_64::instructions::tables::load_tss;
use x86_64::registers::segmentation::Segment;
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable, SegmentSelector};
use x86_64::structures::tss::TaskStateSegment;

use crate::arch::{STACK_SIZE, Stack, stack_top};

pub const DOUBLE_FAULT_IST_INDEX: u16 = 0;

static DF_STACK: Stack<STACK_SIZE> = Stack([0; STACK_SIZE]);
static KERNEL_STACK: Stack<STACK_SIZE> = Stack([0; STACK_SIZE]);

static TSS: Once<TaskStateSegment> = Once::new();
static TABLE: Once<GlobalDescriptorTable> = Once::new();

#[derive(Debug, Clone, Copy)]
pub struct Selectors {
    pub kernel_code: SegmentSelector,
    pub kernel_data: SegmentSelector,
    pub user_code: SegmentSelector,
    pub user_data: SegmentSelector,
    pub tss: SegmentSelector,
}

static SELECTORS: Once<Selectors> = Once::new();

pub fn selectors() -> &'static Selectors {
    SELECTORS.get().expect("gdt not initialized")
}

pub fn init() {
    build_once();
    load_local();
}

pub fn load_local() {
    build_once();
    let table_ref = TABLE.get().expect("gdt missing");
    let selectors = SELECTORS.get().expect("selectors missing");
    table_ref.load();
    unsafe {
        load_tss(selectors.tss);
        CS::set_reg(selectors.kernel_code);
        SS::set_reg(selectors.kernel_data);
        DS::set_reg(selectors.kernel_data);
        ES::set_reg(selectors.kernel_data);
    }
}

fn build_once() {
    if TABLE.is_completed() {
        return;
    }
    let tss_ref = TSS.call_once(|| {
        let mut tss = TaskStateSegment::new();
        tss.interrupt_stack_table[DOUBLE_FAULT_IST_INDEX as usize] = stack_top(&DF_STACK);
        tss.privilege_stack_table[0] = stack_top(&KERNEL_STACK);
        tss
    });

    let mut selectors = None;
    TABLE.call_once(|| {
        let mut table = GlobalDescriptorTable::new();
        let kernel_code = table.append(Descriptor::kernel_code_segment());
        let kernel_data = table.append(Descriptor::kernel_data_segment());
        let user_data = table.append(Descriptor::user_data_segment());
        let user_code = table.append(Descriptor::user_code_segment());
        let tss_selector = table.append(Descriptor::tss_segment(tss_ref));
        selectors = Some(Selectors {
            kernel_code,
            kernel_data,
            user_code,
            user_data,
            tss: tss_selector,
        });
        table
    });
    let selectors = selectors.expect("selectors built");
    SELECTORS.call_once(|| selectors);

    debug_assert_eq!(selectors.kernel_code.0, 0x08);
    debug_assert_eq!(selectors.kernel_data.0, 0x10);
    debug_assert_eq!(selectors.user_data.0, 0x18);
    debug_assert_eq!(selectors.user_code.0, 0x20);
}
