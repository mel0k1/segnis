use std::path::Path;
use std::process::Command;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir");
    let out_dir = std::env::var("OUT_DIR").expect("out dir");
    let src = Path::new(&manifest).join("vdso").join("vdso.c");
    let ver = Path::new(&manifest).join("vdso").join("vdso.ver");
    let vdso = Path::new(&out_dir).join("vdso.so");
    let status = Command::new("gcc")
        .args([
            "-nostdlib",
            "-shared",
            "-fPIC",
            "-O2",
            "-march=x86-64",
            "-mtune=generic",
            "-fno-stack-protector",
            "-fcf-protection=none",
            "-fno-asynchronous-unwind-tables",
            "-Wl,--build-id=none",
            "-Wl,--hash-style=both",
        ])
        .arg(format!("-Wl,--version-script={}", ver.display()))
        .arg("-o")
        .arg(&vdso)
        .arg(&src)
        .status()
        .expect("gcc for vdso");
    assert!(status.success(), "vdso build failed");
    let nm = Command::new("nm")
        .arg("-D")
        .arg(&vdso)
        .output()
        .expect("nm vdso");
    let text = String::from_utf8_lossy(&nm.stdout).into_owned();
    let mut clock_off = String::from("1020");
    for line in text.lines() {
        if line.ends_with(" __vdso_clock_gettime") {
            clock_off = line
                .split_whitespace()
                .next()
                .unwrap_or("1020")
                .trim_start_matches('0')
                .to_string();
            if clock_off.is_empty() {
                clock_off = String::from("0");
            }
        }
    }
    println!("cargo:rustc-env=VDSO_CLOCK_OFF={}", clock_off);
    println!("cargo:rerun-if-changed={}", src.display());
    println!("cargo:rerun-if-changed={}", ver.display());
    println!("cargo:rerun-if-changed=build.rs");
}
