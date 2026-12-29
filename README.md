# segnis

Монолитное ядро для x86_64 на Rust с прицелом на совместимость с Linux ABI. Загружается через Limine boot protocol как higher-half ELF. Большая часть кода - safe Rust: unsafe остался только на boot-границах, MMIO и переключении стека, остальное работает через alloc и обычные коллекции.

## текущее состояние

Каждый пункт проверяется смоук-тестом в qemu, гоняющемся в CI:

- загрузка через Limine, higher-half ELF, прямая карта физической памяти (HHDM)
- вывод в COM1 и в линейный фреймбуфер: шрифт Noto Sans Mono, прокрутка, backspace
- логи через крейт log, уровни INFO и ERROR
- GDT с TSS, IDT, обработка исключений, отдельный стек под double fault
- старый PIC плюс PIT на 100 Гц как источник тиков
- bump-аллокатор фреймов с free-стеком, регионы из карты памяти загрузчика
- куча ядра на talc, 4 МиБ в .bss
- страничные таблицы через OffsetPageTable поверх HHDM
- вход syscall/sysret со сохранением всех регистров, per-CPU область через GS, диспетчер с номерами Linux: write и exit

## сборка и запуск

Нужны rust nightly (версия пинится в rust-toolchain.toml), xorriso и qemu-system-x86_64.

make run собирает ISO, поднимает qemu и печатает серийный лог в stdout. Строка «boot ok» в конце значит, что ядро прошло всю инициализацию и вышло через isa-debug-exit с кодом 33 (его и ждёт CI).

make iso собирает загрузочный ISO, make clean прибирает.

## структура

- src/arch - GDT/TSS, IDT, PIC, PIT, вход syscalls
- src/mem - фреймы, страницы, куча
- src/serial.rs, src/tty.rs, src/logger.rs - вывод

В коде нет комментариев: имена типов и функций должны объяснять себя сами. Rustfmt и clippy с -D warnings закрепляют стиль.

## CI

GitHub Actions собирает ядро, строит ISO на limine v11.4.1, грузит его в qemu без KVM и проверяет код выхода и строку «boot ok» в серийном логе. Любой clippy-warning или расхождение с rustfmt роняет сборку.

## лицензия

MIT, подробности в LICENSE.
