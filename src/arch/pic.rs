use x86_64::instructions::interrupts;
use x86_64::instructions::port::Port;

const MASTER_CMD: u16 = 0x20;
const MASTER_DATA: u16 = 0x21;
const SLAVE_CMD: u16 = 0xa0;
const SLAVE_DATA: u16 = 0xa1;
const IRQ_TIMER: u8 = 0x01;
const IRQ_KEYBOARD: u8 = 0x02;

fn wait() {
    let mut debug = Port::new(0x80u16);
    unsafe { debug.write(0u8) };
}

pub fn init() {
    interrupts::without_interrupts(|| unsafe {
        let mut master_cmd = Port::new(MASTER_CMD);
        let mut master_data = Port::new(MASTER_DATA);
        let mut slave_cmd = Port::new(SLAVE_CMD);
        let mut slave_data = Port::new(SLAVE_DATA);

        master_cmd.write(0x11u8);
        wait();
        slave_cmd.write(0x11u8);
        wait();
        master_data.write(0x20u8);
        wait();
        slave_data.write(0x28u8);
        wait();
        master_data.write(0x04u8);
        wait();
        slave_data.write(0x02u8);
        wait();
        master_data.write(0x01u8);
        wait();
        slave_data.write(0x01u8);
        wait();

        master_data.write(!(IRQ_TIMER | IRQ_KEYBOARD));
        slave_data.write(0xffu8);
    });
}

pub fn end_of_interrupt() {
    let mut cmd = Port::new(MASTER_CMD);
    unsafe { cmd.write(0x20u8) };
}

pub fn mask_timer() {
    interrupts::without_interrupts(|| unsafe {
        let mut data = Port::new(MASTER_DATA);
        data.write(0xfdu8);
    });
}
