use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixListener;
use std::os::unix::net::UnixStream;

unsafe fn syscall3(n: u64, a: u64, b: u64, c: u64) -> i64 {
    let ret;
    core::arch::asm!(
        "syscall",
        inlateout("rax") n => ret,
        in("rdi") a,
        in("rsi") b,
        in("rdx") c,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack)
    );
    ret
}

fn raw_write(bytes: &[u8]) {
    unsafe {
        syscall3(1, 1, bytes.as_ptr() as u64, bytes.len() as u64);
    }
}

fn main() {
    let listener = match UnixListener::bind("/tmp/segnis.sock") {
        Ok(listener) => listener,
        Err(_) => {
            raw_write(b"unix bind failed\n");
            std::process::exit(7);
        }
    };
    let pid = fork();
    if pid == 0 {
        let mut stream = match UnixStream::connect("/tmp/segnis.sock") {
            Ok(stream) => stream,
            Err(_) => {
                raw_write(b"unix conn failed\n");
                std::process::exit(9);
            }
        };
        match stream.write_all(b"hello unix\n") {
            Ok(()) => raw_write(b"child wrote\n"),
            Err(err) => {
                let code = format!("child write err {}\n", err.raw_os_error().unwrap_or(-1));
                raw_write(code.as_bytes());
                std::process::exit(9);
            }
        };
        let mut reply = [0u8; 10];
        match stream.read_exact(&mut reply) {
            Ok(()) => raw_write(b"child read ok\n"),
            Err(err) => {
                let code = format!("child read err {}\n", err.raw_os_error().unwrap_or(-1));
                raw_write(code.as_bytes());
                std::process::exit(9);
            }
        }
        raw_write(&reply);
        raw_write(b"\n");
        if core::str::from_utf8(&reply).unwrap_or("").starts_with("unix echo") {
            raw_write(b"unix ok\n");
        } else {
            raw_write(b"unix bad reply\n");
        }
        raw_write(b"child done\n");
        std::process::exit(0);
    }
    let (mut accepted, _) = match listener.accept() {
        Ok(result) => result,
        Err(_) => {
            raw_write(b"unix accept failed\n");
            std::process::exit(8);
        }
    };
    let mut request = [0u8; 11];
    match accepted.read(&mut request) {
        Ok(count) => {
            let line = format!("parent got {}\n", count);
            raw_write(line.as_bytes());
        }
        Err(err) => {
            let code = format!("parent read err {}\n", err.raw_os_error().unwrap_or(-1));
            raw_write(code.as_bytes());
            std::process::exit(8);
        }
    }
    match accepted.write_all(b"unix echo\n") {
        Ok(()) => raw_write(b"parent wrote\n"),
        Err(err) => {
            let code = format!("parent write err {}\n", err.raw_os_error().unwrap_or(-1));
            raw_write(code.as_bytes());
            std::process::exit(8);
        }
    }
    let _ = accepted.shutdown(Shutdown::Both);
    let mut status = 0u32;
    wait4(-1, &mut status);
    if status >> 8 == 0 {
        raw_write(b"unix pair ok\n");
    } else {
        let line = format!("unix status {}\n", status >> 8);
        raw_write(line.as_bytes());
    }
}

fn fork() -> i32 {
    unsafe { syscall3(57, 0, 0, 0) as i32 }
}

fn wait4(pid: i32, status: &mut u32) -> i32 {
    unsafe { syscall3(61, (-1i64) as u64, status as *mut u32 as u64, 0) as i32 }
}
