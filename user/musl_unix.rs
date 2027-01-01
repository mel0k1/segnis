use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixListener;
use std::os::unix::net::UnixStream;

fn main() {
    let listener = match UnixListener::bind("/tmp/segnis.sock") {
        Ok(listener) => listener,
        Err(_) => {
            println!("unix bind failed");
            std::process::exit(7);
        }
    };
    let pid = fork();
    if pid == 0 {
        // child: client
        let mut stream = match UnixStream::connect("/tmp/segnis.sock") {
            Ok(stream) => stream,
            Err(_) => std::process::exit(9),
        };
        stream.write_all(b"hello unix\n").expect("unix write");
        let mut reply = [0u8; 11];
        stream.read_exact(&mut reply).expect("unix read");
        if core::str::from_utf8(&reply).unwrap_or("").starts_with("unix echo") {
            println!("unix ok");
        } else {
            println!("unix bad reply");
        }
        std::process::exit(0);
    }
    // parent: server
    let (mut accepted, _) = match listener.accept() {
        Ok(result) => result,
        Err(_) => {
            println!("unix accept failed");
            std::process::exit(8);
        }
    };
    let mut request = [0u8; 12];
    accepted.read(&mut request).expect("unix read");
    accepted
        .write_all(b"unix echo\n")
        .expect("unix write");
    let _ = accepted.shutdown(Shutdown::Both);
    let mut status = 0u32;
    wait4(-1, &mut status);
    if status >> 8 == 0 {
        println!("unix pair ok");
    }
}

fn fork() -> i32 {
    unsafe { syscall1(57, 0) as i32 }
}

fn wait4(pid: i32, status: &mut u32) -> i32 {
    unsafe { syscall4(61, (-1i64) as u64, status as *mut u32 as u64, 0, 0) as i32 }
}

unsafe fn syscall1(n: u64, a: u64) -> i64 {
    let ret: i64;
    core::arch::asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a,
        lateout("rcx") _, lateout("r11") _,
        options(nostack)
    );
    ret
}

unsafe fn syscall4(n: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let ret: i64;
    core::arch::asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d,
        lateout("rcx") _, lateout("r11") _,
        options(nostack)
    );
    ret
}
