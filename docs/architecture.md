# Архитектура segnis

Монолитное 64-битное ядро на Rust с Linux ABI. Собирается в ELF-образ
`target/release/segnis`, упаковывается в ISO загрузчиком Limine.

## Загрузка

- Limine boot protocol: запросы лежат в секции `.requests` (`src/main.rs`)
- Ядро получает HHDM (прямое отображение физической памяти), кадры MP/SMP,
  framebuffer
- Limine компилируется из исходников (`make -C limine limine`), BIOS/UEFI
  файлы копируются в ISO (`make iso`)

## Этапы инициализации (`src/main.rs`)

1. serial лог, hhdm, framebuffer
2. heap (talc), пейджинг, аллокатор фреймов с per-CPU кэшем
3. LAPIC (xAPIC/x2APIC), калибровка таймера по PIT
4. разбор MADT, подъём AP-ядер через Limine SMP-запрос
5. GDT/TSS per-CPU, IDT, syscall-entry (syscall/sysret через LStar/Star/SFMask)
6. PCI ECAM скан, VirtIO-blk/net, FAT32 + ext4 + initfs, DHCP
7. главный поток уходит в idle, ядро живёт на прерываниях и задачах

## Per-CPU и планировщик (`src/arch/percpu.rs`, `src/task.rs`)

- GS base указывает на per-CPU область; вход в syscall переставляет RSP на
  ядерный стек через GS-относительные поля
- per-CPU очереди готовых задач, кража задач между ядрами (work stealing)
- контекст-свитч `_switch_stacks` (callee-saved регистры) +
  `finish_switch(prev)` — prev после переключения возвращается в очередь
  готовых; fork-entry обязан вызвать `fork_start(last)` по той же причине
- спящий режим: `time::sleep_ticks`, таймер — LAPIC timer

## Память (`src/mem/`)

- `frame.rs` — физические фреймы, per-CPU кэш на 16 фреймов, `alloc_contig`
  для DMA
- `heap.rs` — talc для объектов ядра
- `aspace.rs`/`paging.rs` — клоны таблиц страниц ядра для каждого процесса,
  HHDM маппится у всех
- адресное пространство процесса: heap `0x5000_0000..0x5800_0000` (brk),
  mmap-область `0x6000_0000..0x6800_0000`, стек `0x7000_0000_0000`

## Процессы (`src/process.rs`)

- до 16 процессов, отдельные таблицы страниц, fd-таблица (до 8 дескрипторов)
- pid/pgid/sid, wait4 по группам, fork копирует fd-таблицу и VMA
- execve перезагружает адресное пространство (`prepare_exec`) и строит
  пользовательский стек с argv/envp/auxv

## Пользовательский режим (`src/user.rs`)

- ELF-загрузчик (goblin): PT_LOAD сегменты, права R/W/X по флагам
  сегмента, NX включён; ET_EXEC грузится по фиксированным адресам,
  ET_DYN (static-pie) — с базой 0x400000
- стек при exec строится в формате Linux: argc, argv, NULL, envp, NULL,
  auxv (AT_PAGESZ, AT_RANDOM, AT_PHDR/PHENT/PHNUM, AT_ENTRY, AT_UID/EUID/
  GID/EGID, AT_HWCAP, AT_CLKTCK, AT_SECURE, AT_EXECFN, AT_NULL)
- TLS: arch_prctl(ARCH_SET_FS) сохраняет FS base per-process и
  восстанавливает при каждом переключении задач
- проверено: статический Rust-бинарник под x86_64-unknown-linux-musl
  (static-pie) запускается без правок (user/musl_hello.rs)
- ring 3: вход через `iretq`, syscall — через `syscall/sysret`
- Linux ABI: errno отрицательным кодом в RAX, структура стека при execve
  как у Linux (argc/argv/envp/auxv)

## Файловые системы (`src/fs/`)

см. [filesystems.md](filesystems.md)

## Сеть (`src/net.rs`)

см. [network.md](network.md)

## Системные вызовы

см. [syscalls.md](syscalls.md)

## Тестирование

см. [testing.md](testing.md)
