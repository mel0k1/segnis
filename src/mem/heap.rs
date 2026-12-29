use alloc::vec::Vec;

use log::info;
use spinning_top::RawSpinlock;
use talc::{DefaultBinning, TalcLock, min_first_heap_size, source::Claim};

const HEAP_SIZE: usize = 4 * 1024 * 1024;

#[global_allocator]
static ALLOCATOR: TalcLock<RawSpinlock, Claim> = TalcLock::new(unsafe {
    static mut ARENA: [u8; min_first_heap_size::<DefaultBinning>() + HEAP_SIZE] =
        [0; min_first_heap_size::<DefaultBinning>() + HEAP_SIZE];
    Claim::array(&raw mut ARENA)
});

pub fn init() {
    let mut values = Vec::new();
    for i in 0..64u32 {
        values.push(i);
    }
    let sum: u32 = values.iter().sum();
    assert_eq!(sum, 2016);
    drop(values);
    info!("heap ok");
}
