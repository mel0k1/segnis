KERNEL := target/x86_64-unknown-none/release/segnis
LIMINE_VERSION := v11.4.1

.PHONY: build iso run clean

user.elf: user/user.S
	gcc -static -nostdlib -Wl,--build-id=none -Ttext=0x400000 user/user.S -o user.elf

app.elf: user/app.S
	gcc -static -nostdlib -Wl,--build-id=none -Ttext=0x400000 user/app.S -o app.elf

build: user.elf app.elf
	cargo build --release

limine:
	test -f limine/limine || { git clone https://github.com/limine-bootloader/limine.git --branch=$(LIMINE_VERSION)-binary --depth=1 limine; $(MAKE) -C limine limine; }

iso: build limine
	mkdir -p iso_root/boot/kernel iso_root/boot/limine iso_root/EFI/BOOT
	cp $(KERNEL) iso_root/boot/kernel/segnis
	cp limine/limine-bios.sys limine/limine-bios-cd.bin limine/limine-uefi-cd.bin iso_root/boot/limine/
	cp limine/BOOTX64.EFI limine/BOOTIA32.EFI iso_root/EFI/BOOT/
	cp limine.conf iso_root/boot/limine/
	xorriso -as mkisofs -b boot/limine/limine-bios-cd.bin -no-emul-boot -boot-load-size 4 -boot-info-table --efi-boot boot/limine/limine-uefi-cd.bin -efi-boot-part --efi-boot-image --protective-msdos-label iso_root -o segnis.iso
	limine/limine bios-install segnis.iso

run: iso
	qemu-system-x86_64 -M q35 -m 512M -smp 4 -display none -serial stdio -device isa-debug-exit,iobase=0xf4,iosize=0x04 -no-reboot -cdrom segnis.iso

clean:
	cargo clean
	rm -rf iso_root segnis.iso limine user.elf app.elf
