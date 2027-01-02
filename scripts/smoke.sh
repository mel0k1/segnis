#!/bin/bash
set -e
export PATH=/home/z/.cargo/bin:/tmp/rootfs/usr/bin:/tmp/rootfs/usr/sbin:/tmp/rootfs/sbin:$PATH
export LD_LIBRARY_PATH=/tmp/rootfs/lib/x86_64-linux-gnu:/tmp/rootfs/usr/lib/x86_64-linux-gnu
cd /home/z/projects/draft-6ef64a24-fd55-4b4e-a6cb-7bc384e8c27b/segnis
make iso > /tmp/iso.log 2>&1 || { tail -20 /tmp/iso.log; exit 1; }
truncate -s 8M /tmp/disk.img
mkfs.vfat -F 32 /tmp/disk.img > /dev/null
printf "hello from fat disk\n" > /tmp/DISK.TXT
mcopy -i /tmp/disk.img /tmp/DISK.TXT ::/DISK.TXT
truncate -s 8M /tmp/ext4.img
mkfs.ext4 -F -b 1024 -I 128 -O ^metadata_csum,^64bit,^dir_index,^resize_inode,^has_journal /tmp/ext4.img > /dev/null 2>&1
printf "hello from ext4\n" > /tmp/EXT4.TXT
debugfs -w -R "write /tmp/EXT4.TXT TEST.TXT" /tmp/ext4.img > /dev/null 2>&1
export PATH=/home/z/.cargo/bin:$PATH
MUSL="--edition 2021 -C opt-level=s -C debuginfo=0 -C strip=symbols -C panic=abort --target x86_64-unknown-linux-musl -C link-self-contained=yes"
rustc $MUSL user/musl_hello.rs -o /tmp/MUSL.BIN > /tmp/musl.log 2>&1 || { cat /tmp/musl.log; exit 1; }
debugfs -w -R "write /tmp/MUSL.BIN MUSL.BIN" /tmp/ext4.img > /dev/null 2>&1
rustc $MUSL user/musl_fs.rs -o /tmp/FS.BIN > /tmp/fs.log 2>&1 || { cat /tmp/fs.log; exit 1; }
debugfs -w -R "write /tmp/FS.BIN FS.BIN" /tmp/ext4.img > /dev/null 2>&1
rustc $MUSL user/musl_time.rs -o /tmp/TIME.BIN > /tmp/time.log 2>&1 || { cat /tmp/time.log; exit 1; }
debugfs -w -R "write /tmp/TIME.BIN TIME.BIN" /tmp/ext4.img > /dev/null 2>&1
rustc $MUSL user/musl_threads.rs -o /tmp/THREADS.BIN > /tmp/threads.log 2>&1 || { cat /tmp/threads.log; exit 1; }
debugfs -w -R "write /tmp/THREADS.BIN THREADS.BIN" /tmp/ext4.img > /dev/null 2>&1
rustc $MUSL -C link-arg=-lc user/musl_fault.rs -o /tmp/FAULT.BIN > /tmp/fault.log 2>&1 || { cat /tmp/fault.log; exit 1; }
debugfs -w -R "write /tmp/FAULT.BIN FAULT.BIN" /tmp/ext4.img > /dev/null 2>&1
rustc $MUSL user/musl_tcp.rs -o /tmp/TCP.BIN > /tmp/tcp.log 2>&1 || { cat /tmp/tcp.log; exit 1; }
debugfs -w -R "write /tmp/TCP.BIN TCP.BIN" /tmp/ext4.img > /dev/null 2>&1
rustc $MUSL user/musl_unix.rs -o /tmp/UNIX.BIN > /tmp/unix.log 2>&1 || { cat /tmp/unix.log; exit 1; }
debugfs -w -R "write /tmp/UNIX.BIN UNIX.BIN" /tmp/ext4.img > /dev/null 2>&1
rustc $MUSL user/musl_fuzz.rs -o /tmp/FZ.BIN > /tmp/fuzz.log 2>&1 || { cat /tmp/fuzz.log; exit 1; }
debugfs -w -R "write /tmp/FZ.BIN FZ.BIN" /tmp/ext4.img > /dev/null 2>&1
rustc $MUSL user/musl_stress.rs -o /tmp/STRESS.BIN > /tmp/stress.log 2>&1 || { cat /tmp/stress.log; exit 1; }
debugfs -w -R "write /tmp/STRESS.BIN STRESS.BIN" /tmp/ext4.img > /dev/null 2>&1
cp /lib/x86_64-linux-gnu/ld-linux-x86-64.so.2 /tmp/ld-linux-x86-64.so.2
cp /lib/x86_64-linux-gnu/libc.so.6 /tmp/libc.so.6
cat > /tmp/hello_glibc.c <<'HL'
#include <stdio.h>
#include <stdlib.h>
int main(void) {
  char *copy = malloc(64);
  if (copy == 0) { return 3; }
  for (int i = 0; i < 64; i++) { copy[i] = 0; }
  printf("glibc ok %s %d\n", "heap", 42);
  free(copy);
  return 0;
}
HL
gcc -no-pie -fno-pie -fcf-protection=none -march=x86-64 -mno-avx -mno-avx2 -static /tmp/hello_glibc.c -o /tmp/hello_glibc_static
printf "mkdir bin\ncd bin\nwrite /tmp/busybox busybox\nwrite /tmp/hello_glibc_static hello\n" > /tmp/fs1.cmds
debugfs -w -f /tmp/fs1.cmds /tmp/ext4.img > /dev/null 2>&1
cp /tmp/alpine/bin/busybox /tmp/busybox 2>/dev/null || true
cp /tmp/alpine/lib/ld-musl-x86_64.so.1 /tmp/ld-musl-x86_64.so.1 2>/dev/null || true
cp /tmp/ld-musl-x86_64.so.1 /tmp/libc.musl-x86_64.so.1 2>/dev/null || true
printf "mkdir bin\ncd bin\nwrite /tmp/busybox busybox\n" > /tmp/fs1.cmds
debugfs -w -f /tmp/fs1.cmds /tmp/ext4.img > /dev/null 2>&1
printf "mkdir lib\ncd lib\nwrite /tmp/ld-musl-x86_64.so.1 ld-musl-x86_64.so.1\nwrite /tmp/libc.musl-x86_64.so.1 libc.musl-x86_64.so.1\n" > /tmp/fs2.cmds
debugfs -w -f /tmp/fs2.cmds /tmp/ext4.img > /dev/null 2>&1
ls -la /tmp/alpine/bin/busybox /tmp/alpine/lib/ld-musl-x86_64.so.1 > /dev/null 2>&1 || { echo "alpine files missing"; exit 1; }
set +e
timeout 420 qemu-system-x86_64 -L /tmp/qrom -bios /tmp/qrom/bios-256k.bin -M q35 -m 512M -smp 4 \
  -display none -serial file:/tmp/serial.log \
  -device isa-debug-exit,iobase=0xf4,iosize=0x04 -no-reboot \
  -boot order=d -drive file=/tmp/disk.img,format=raw,if=virtio,cache=writethrough -drive file=/tmp/ext4.img,format=raw,if=virtio,cache=writethrough \
  -netdev user,id=net0,hostfwd=tcp::12345-:12345,hostfwd=udp::12346-:12346,hostfwd=udp::12350-:12350 \
  -device virtio-net-pci,netdev=net0 -monitor unix:/tmp/qmon.sock,server,nowait -cdrom segnis.iso > /tmp/qemu.err 2>&1 &
qemu_pid=$!
python3 net_test.py
test_result=$?
wait $qemu_pid
code=$?
set -e
echo "exit code: $code, net test: $test_result"
[ -s /tmp/qemu.err ] && tail -5 /tmp/qemu.err
tail -60 /tmp/serial.log
mtype -i /tmp/disk.img ::/OUT.TXT
