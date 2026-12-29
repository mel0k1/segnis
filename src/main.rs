#![no_std]
#![no_main]
#![feature(abi_x86_interrupt)]

mod arch;
mod logger;
mod mem;
mod serial;
mod task;
mod tty;

extern crate alloc;

use core::panic::PanicInfo;

use limine::request::{FramebufferRequest, HhdmRequest, MemmapRequest};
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
#[unsafe(link_section = ".requests_end_marker")]
static REQUESTS_END: RequestsEndMarker = RequestsEndMarker::new();

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    serial::init();
    logger::init();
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

    arch::gdt::init();
    info!("gdt ok");
    arch::idt::init();
    info!("idt ok");
    arch::pic::init();
    info!("pic ok");
    arch::pit::init();
    info!("pit ok");

    mem::heap::init();

    let mut mapper = mem::paging::init(hhdm);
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

    task::init();
    task::spawn(task::worker_a);
    task::spawn(task::worker_b);

    arch::lapic::init(&mut mapper);
    arch::lapic::calibrate();
    arch::lapic::start_timer();
    arch::pic::mask_timer();
    info!("lapic timer ok");

    arch::syscall::init();
    info!("syscall ok");

    x86_64::instructions::interrupts::enable();
    arch::time::sleep_ticks(20);
    info!("ticks {}", arch::time::ticks());

    tty::write_str("boot ok\n");
    info!("boot ok");
    arch::qemu_exit(0x10);
}

#[panic_handler]
fn panic_handler(info: &PanicInfo) -> ! {
    error!("panic: {info}");
    arch::qemu_exit(0);
}
