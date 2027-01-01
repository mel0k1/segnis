use limine::mp::MpInfo;
use limine::request::MpRequest;
use log::info;

use crate::arch::{gdt, idt, lapic, percpu, syscall};
use crate::mem::paging;
use crate::task;

#[used]
#[unsafe(link_section = ".requests")]
static SMP_REQUEST: MpRequest = MpRequest::new(0);

pub fn bringup() {
    let Some(response) = SMP_REQUEST.response() else {
        log::error!("no smp response");
        return;
    };
    info!(
        "smp: {} cpus, bsp lapic {}",
        response.cpus().len(),
        response.bsp_lapic_id
    );
    let mut cpu = 1usize;
    for mp in response.cpus() {
        if mp.lapic_id == response.bsp_lapic_id {
            continue;
        }
        if cpu >= percpu::MAX_CPUS {
            break;
        }
        percpu::setup(cpu, mp.lapic_id);
        mp.bootstrap(ap_entry, cpu as u64);
        info!("smp: waking cpu {} lapic {}", cpu, mp.lapic_id);
        cpu += 1;
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ap_entry(mp: &MpInfo) -> ! {
    let cpu = mp.extra_argument() as usize;
    unsafe {
        x86_64::registers::control::Cr0::update(|flags| {
            flags.remove(x86_64::registers::control::Cr0Flags::EMULATE_COPROCESSOR);
            flags.insert(x86_64::registers::control::Cr0Flags::MONITOR_COPROCESSOR);
        });
        x86_64::registers::control::Cr4::update(|flags| {
            flags.insert(x86_64::registers::control::Cr4Flags::OSFXSR);
            flags.insert(x86_64::registers::control::Cr4Flags::OSXMMEXCPT_ENABLE);
        });
    }
    let mut mapper = paging::init(paging::hhdm_offset());
    gdt::load_local(cpu);
    percpu::init_local(cpu);
    idt::load_local();
    lapic::init_local(&mut mapper);
    syscall::init_local(cpu);
    crate::task::spawn_idle(cpu);
    lapic::start_timer();
    let percpu = percpu::current();
    percpu.online = true;
    info!("cpu {} online lapic {}", percpu.id, percpu.lapic_id);
    task::idle()
}
