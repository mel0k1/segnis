# Тестирование

## Smoke локально

```sh
scripts/smoke.sh
```

- собирает ISO (`make iso`), создаёт два диска: FAT32 (8 МБ) и ext4
  (8 МБ, `mkfs.ext4 -F -b 1024 -I 128 -O ^metadata_csum,^64bit,^dir_index,^resize_inode`)
- кладёт `TEST.TXT` в ext4 через debugfs
- поднимает qemu (q35, 4 CPU, 512 МБ, virtio-blk ×2, virtio-net с
  hostfwd 12345/12346/12350) и запускает `net_test.py`
- qemu ищет ROM в `/tmp/qrom` (`-L /tmp/qrom`), инструменты — в
  `/tmp/rootfs/usr/bin` и `/tmp/rootfs/usr/sbin`

## CI

GitHub Actions (`.github/workflows/ci.yml`):

- `check`: сборка `user.elf`/`app.elf` gcc, `cargo fmt --check`,
  `cargo clippy -D warnings`
- `boot`: smoke с retry ×3 (`run_smoke.sh`) и grep-проверка маркеров по
  serial-логу

## Маркеры пользователя (user.S)

Собственный тест раннер в ассемблере, каждый шаг печатает маркер:

| Маркер | Проверка |
|---|---|
| pid ok | getpid == 1 |
| brk ok | brk(0) в области heap |
| close ok | open/read/close initfs |
| disk ok | чтение FAT32 |
| fat write ok | запись в `/fat/OUT.TXT` |
| mmap ok | mmap анонимных страниц, чтение/запись, munmap |
| ext4 read ok | чтение `TEST.TXT` из ext4 |
| ext4 payload ok | содержимое созданного файла верно |
| ext4 write ok | create/write/read/close на ext4 |
| tty ok | `/dev/tty` read/write/close |
| sock send ok | bind UDP-сокета |
| sock recv ok | обмен UDP с хостом (или `sock recv skip` по таймауту) |
| fork ok / wait ok | fork + wait4 со статусом 0x700 |
| sendfile ok | копирование initfs-файла через sendfile |
| pgid ok | setpgid/getpgid/getpid в ребёнке |
| groups ok | setsid/getsid/getpgid в родителе |
| pipe payload ok / pipe ok | передача данных через pipe между fork-половинами |
| exec ok / wait exec ok | execve `HELLO.BIN` с argv, статус 0x900 |

Хост после прогона проверяет `debugfs -R "cat /NEW.TXT"` — данные
нативной записи ext4 попали в образ.

## Нестабильность qemu

TCG редко падает (`iotlb_to_section`, `msix_table_mmio_write` ассерты) —
поэтому CI перезапускает smoke до трёх раз.

## Юзерные бинари

- `user/user.S` — тест-раннер (gcc, `user.elf`)
- `user/app.S` — приложение для execve (`HELLO.BIN`, печатает argv)
- `user/musl_*.rs` — musl-бинэры: hello, fs, time, threads, fault (этап 14)

## Маркеры этапа 14 (FAULT.BIN)

| Маркер | Проверка |
|---|---|
| devnull ok | запись/чтение /dev/null, /dev/zero, /dev/urandom |
| procfs ok | /proc/meminfo, cmdline, maps, exe |
| cow ok | CoW-форк: ребёнок правит .data, родитель видит оригинал |
| segv ok | SIGSEGV-обработчик доставлен, выход с кодом 17 |
| segv death ok | ребёнок без обработчика умирает по сигналу 11 |
| fault ok | user.S дождался кода 0 от FAULT.BIN |
