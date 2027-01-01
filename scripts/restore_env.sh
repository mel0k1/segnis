#!/bin/bash
set -e
export PATH=/home/z/.cargo/bin:/tmp/rootfs/sbin:$PATH
if ! rustup show | grep -q nightly-2026-12-18; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain nightly-2026-12-18 --profile minimal
fi
rustup target add x86_64-unknown-none x86_64-unknown-linux-musl
APTOPT="-o Dir::Etc::sourcelist=/tmp/aptconf/apt/etc/apt/sources.list -o Dir::State=/tmp/aptconf/apt/var/lib/apt -o Dir::State::Status=/tmp/aptconf/apt/status -o Dir::Cache=/tmp/aptconf/apt/var/cache/apt"
mkdir -p /tmp/aptconf/apt/etc/apt/sources.list.d /tmp/aptconf/apt/var/lib/apt/lists/partial /tmp/aptconf/apt/var/cache/apt/archives/partial /tmp/rootfs /tmp/qrom /tmp/debs
cat > /tmp/aptconf/apt/etc/apt/sources.list <<'SRCEOF'
deb http://deb.debian.org/debian bookworm main
deb http://deb.debian.org/debian trixie main
SRCEOF
touch /tmp/aptconf/apt/status
apt-get $APTOPT update -qq 2>/dev/null
cd /tmp/debs && rm -f ./*.deb
apt-get $APTOPT download \
  "qemu-system-x86=1:7.2+dfsg-7+deb12u18+b3" \
  "qemu-system-common=1:7.2+dfsg-7+deb12u18+b3" \
  "qemu-system-data=1:7.2+dfsg-7+deb12u18" \
  seabios \
  "e2fsprogs=1.47.0-2+b2" \
  "libext2fs2=1.47.0-2+b2" \
  libcom-err2 libss2 \
  mtools dosfstools "xorriso=1.5.4-4" "libisoburn1=1:1.5.4-4" "libisofs6=1:1.5.4-4" "libburn4=1:1.5.4-4" \
  libfuse3-3 liburing2 libslirp0 libseccomp2 libepoxy0 libgbm1 libdrm2 \
  libjpeg62-turbo libusb-1.0-0 libusbredirparser1 libvdeplug2 libpmem1 \
  libibverbs1 librdmacm1 libnuma1 libcurl4 libsnappy1v5 libbz2-1.0 \
  liblzo2-2 libglib2.0-0 libpixman-1-0 libffi8 libpcre2-8-0 libselinux1 \
  libsasl2-2 libkrb5-3 libk5crypto3 libkeyutils1 libgnutls30 libhogweed6 \
  libnettle8 libtasn1-6 libp11-kit0 libunwind8 liblzma5 libzstd1 libssh-4 \
  libssh2-1t64 libcapstone4 libaio1 libbpf1 libcacard0 libdaxctl1 libfdt1 \
  libcap-ng0 libcap2 libgcc-s1 2>/dev/null | grep -c "^Get" || true
for f in /tmp/debs/*.deb; do
  dpkg-deb -x "$f" /tmp/rootfs 2>/dev/null || true
done
cp /tmp/rootfs/usr/share/seabios/* /tmp/qrom/ 2>/dev/null || true
cp /tmp/rootfs/usr/share/qemu/* /tmp/qrom/ 2>/dev/null || true
export LD_LIBRARY_PATH=/tmp/rootfs/lib/x86_64-linux-gnu:/tmp/rootfs/usr/lib/x86_64-linux-gnu
/tmp/rootfs/usr/bin/qemu-system-x86_64 --version | head -1
/tmp/rootfs/sbin/mkfs.ext4 -V 2>&1 | head -1
/tmp/rootfs/sbin/debugfs -V 2>&1 | head -1
ls /tmp/qrom/bios-256k.bin
echo "restore done"
