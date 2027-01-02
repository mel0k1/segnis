#![no_std]
#![no_main]
#![feature(abi_x86_interrupt)]

mod arch;
mod fs;
mod logger;
mod mem;
mod net;
mod process;
mod serial;
mod task;
mod tty;
mod user;

extern crate alloc;

use core::panic::PanicInfo;

use limine::request::{FramebufferRequest, HhdmRequest, MemmapRequest, RsdpRequest};
use limine::{BaseRevision, RequestsEndMarker, RequestsStartMarker};
use log::{error, info};
use x86_64::VirtAddr;

#[used]
#[unsafe(link_section = ".requests_start_marker")]
static REQUESTS_START: RequestsStartMarker = RequestsStartMarker::new();

#[used]
#[unsafe(link_section = ".requests")]
static BASE_REVISION: BaseRevision = BaseRevision::with_revision(3);

#[used]
#[unsafe(link_section = ".requests")]
static HHDM_REQUEST: HhdmRequest = HhdmRequest::new();

#[used]
#[unsafe(link_section = ".requests")]
static MEMMAP_REQUEST: MemmapRequest = MemmapRequest::new();

#[used]
#[unsafe(link_section = ".requests")]
static FRAMEBUFFER_REQUEST: FramebufferRequest = FramebufferRequest::new();

#[used]
#[unsafe(link_section = ".requests")]
static RSDP_REQUEST: RsdpRequest = RsdpRequest::new();

#[used]
#[unsafe(link_section = ".requests_end_marker")]
static REQUESTS_END: RequestsEndMarker = RequestsEndMarker::new();

static USER_ELF: &[u8] = include_bytes!("../user.elf");

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    serial::init();
    logger::init();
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
    info!("segnis 0.1.0");

    let supported = BASE_REVISION.is_supported()
        || BASE_REVISION
            .actual_revision()
            .is_some_and(|revision| revision <= 3);
    if !supported {
        error!("unsupported limine base revision");
        arch::qemu_exit(0);
    }

    let hhdm = match HHDM_REQUEST.response() {
        Some(response) => response.offset,
        None => {
            error!("no hhdm response");
            arch::qemu_exit(0);
        }
    };
    info!("hhdm {:#x}", hhdm);

    if let Some(response) = FRAMEBUFFER_REQUEST.response()
        && let Some(&framebuffer) = response.framebuffers().first()
    {
        tty::init(framebuffer);
        tty::write_str("segnis 0.1.0\n");
        info!(
            "framebuffer {}x{}x{}",
            framebuffer.width, framebuffer.height, framebuffer.bpp
        );
    }

    arch::percpu::setup(0, 0);
    arch::percpu::by_cpu(0).online = true;
    task::init();
    task::spawn_idle(0);
    arch::gdt::init(0);
    arch::syscall::init_local(0);
    info!("percpu ok");
    arch::idt::init();
    info!("idt ok");
    arch::pic::init();
    info!("pic ok");
    let epoch = arch::cmos::epoch_seconds();
    arch::time::set_epoch(epoch);
    info!("rtc epoch {}", epoch);
    arch::pit::init();
    info!("pit ok");

    mem::heap::init();

    let mut mapper = mem::paging::init(hhdm);
    mem::aspace::note_boot();
    let entry: extern "C" fn() -> ! = _start;
    let code_virt = VirtAddr::new(entry as usize as u64);
    match mem::paging::translate(&mapper, code_virt) {
        Some(phys) => {
            let roundtrip = mem::paging::translate(&mapper, mem::paging::phys_to_virt(phys));
            debug_assert_eq!(roundtrip, Some(phys));
            info!(
                "kernel code {:#x} -> {:#x}",
                code_virt.as_u64(),
                phys.as_u64()
            );
        }
        None => {
            error!("kernel code translation failed");
            arch::qemu_exit(0);
        }
    }
    info!("paging ok");

    match MEMMAP_REQUEST.response() {
        Some(response) => mem::frame::init(response.entries()),
        None => {
            error!("no memmap response");
            arch::qemu_exit(0);
        }
    }

    let frame_a = match mem::frame::alloc() {
        Some(frame) => frame,
        None => {
            error!("frame alloc failed");
            arch::qemu_exit(0);
        }
    };
    mem::frame::free(frame_a);
    let frame_b = mem::frame::alloc().expect("frame realloc");
    debug_assert_eq!(frame_a, frame_b);
    mem::frame::free(frame_b);
    info!("frames used {}", mem::frame::used_frames());
    arch::idt::early_boot_done();

    arch::lapic::init(&mut mapper);

    arch::percpu::by_cpu(0).lapic_id = arch::lapic::self_lapic_id();
    info!("bsp lapic {}", arch::percpu::by_cpu(0).lapic_id);

    arch::madt::parse(rsdp_address(), BASE_REVISION.is_supported());

    arch::lapic::calibrate();

    arch::smp::bringup();
    info!("smp ok");

    for _ in 0..6 {
        task::spawn(task::worker_entry);
    }
    info!("tasks spawned");

    arch::pci::init(rsdp_address());
    if fs::fat::init() {
        info!("fat32 volume ok");
    } else {
        error!("fat32 volume missing");
    }
    if fs::ext4::mount() {
        info!("ext4 volume ok");
    } else {
        error!("no ext4 volume");
    }
    if net::init() {
        task::spawn(net::worker);
    } else {
        error!("no virtio net device");
    }

    let Some(process_handle) = process::alloc_process() else {
        error!("no process slot");
        arch::qemu_exit(0);
    };
    let Some(info) = user::load(USER_ELF, process_handle) else {
        error!("user elf load failed");
        arch::qemu_exit(0);
    };
    info!("user image {:#x}", info.entry);
    task::spawn_user(info.entry, crate::user::USER_STACK_TOP, process_handle);

    arch::lapic::start_timer();
    arch::pic::mask_timer();
    info!("lapic timer ok");

    x86_64::instructions::interrupts::enable();
    arch::time::sleep_ticks(60);
    info!("main awake, ticks {}", arch::time::ticks());
    info!("sleep done");

    tty::write_str("boot ok\n");
    info!("boot ok");
    if net::present() {
        let deadline = arch::time::ticks() + 26000;
        while arch::time::ticks() < deadline
            && !(net::exchanged() && process::is_exited(process_handle))
        {
            arch::time::sleep_ticks(10);
        }
        if !net::exchanged() {
            error!(
                "net exchange incomplete, tcp {} udp {}",
                net::tcp_exchanged(),
                net::udp_exchanged()
            );
        }
    }
    let (tick_max, tick_count) = arch::idt::tick_stats();
    info!(
        "frames used {}, tick max {} cycles over {} ticks",
        mem::frame::used_frames(),
        tick_max,
        tick_count
    );
    arch::qemu_exit(0x10);
}

fn rsdp_address() -> usize {
    match RSDP_REQUEST.response() {
        Some(response) => response.address as usize,
        None => 0,
    }
}

#[panic_handler]
fn panic_handler(info: &PanicInfo) -> ! {
    error!("panic: {info}");
    arch::qemu_exit(0);
}
