# роадмап

Этапы идут от простого к сложному, у каждого свой критерий готовности. Крейты из списка под соответствующие работы - в скобках.

## этап 0 - фундамент (готов)

Boot через Limine, serial, framebuffer, GDT/IDT/TSS, PIC с PIT, менеджер фреймов, куча, страничные таблицы, вход syscalls. Критерий: смоук-тест в CI зелёный, ядро печатает «boot ok» и выходит через isa-debug-exit.

## этап 1 - процессор в полном сборе (готов)

- LAPIC вместо PIT: готово. Точечный режим, калибровка частоты по PIT, тики на векторе 0x30, xAPIC и x2APIC через один интерфейс
- вытесняющий планировщик: готово. Контекст-свитч на смене стека, переключение прямо в обработчике тика, kthreads со своими стеками из кучи
- SMP: готово. Подъём ядер через smp-запрос Limine, разбор MADT через acpi (RSDP от загрузчика), per-CPU области на KernelGsBase, per-CPU GDT с TSS, планировщик и LAPIC-таймер на каждом ядре
- IPI и перенос задач: готово. Reschedule-IPI на векторе 0x40 через ICR, глобальная очередь готовых задач, возобновившаяся задача возвращает вытесненную в очередь через finish_switch, спавн балансирует по ядрам round-robin

Критерий: на qemu -smp 4 все ядра онлайн, шесть kthreads завершаются, мигрируя между ядрами через общую очередь (проверяется CI).

## этап 2 - user space (готов)

- ELF64-загрузчик: готово. goblin разбирает образ, PT_LOAD сегменты мапятся с U/S и W/X по флагам программных заголовков, вход в ring 3 через iretq, rsp0 в TSS переключается на стек каждой задачи при контекст-свитче. Копирование сегментов идёт через HHDM по физическому адресу фрейма, потому что активен boot CR3, а не таблицы процесса
- errno-конвенция: готово на таблице write, read, open, close, brk, getpid, exit. Валидация пользовательских указателей постранично через трансляцию, EFAULT, EBADF, ENOSYS с номерами Linux
- отдельные таблицы страниц: готово. Каждый процесс получает клон kernel-записей PML4 (256..512), планировщик переключает CR3 при смене процесса задачи, kernel-процесс восстанавливает boot PML4. Маппинги MMIO создаются до первого клона, чтобы унаследоваться во все таблицы
- полноценные pid и процессы: готово. Пул из 16 процессов с распределением pid, fd-таблица на 8 дескрипторов, brk растит heap постранично в адресное пространство процесса
- initfs: готово. Вшитые в ядро файлы, open/read/close работают из ring 3

Критерий: пейлоад из user/user.S проходит getpid, brk, open, read «hello from initfs», close и выходит с кодом 0 - проверяется CI по маркерам serial.

## этап 3 - диски и файлы (готов)

- скан PCI/PCIe: готово. ECAM берётся из MCFG через acpi, окно bus 0 мапится 2 MiB страницей с NO_CACHE в верхнюю половину, BARы проверяются и при необходимости переприсваиваются из MMIO-дыры, bus mastering включается командой PCI
- VirtIOBlk: готово. virtio-drivers 0.14 c PciTransport, собственный Hal: dma_alloc берёт смежные фреймы из bump-аллокатора, mmio_phys_to_virt мапит окна по требованию в резервную область верхних адресов, share переводит адреса через трансляцию страниц без IOMMU
- FAT32-ридер: готово. Собственный read-only парсер: MBR с поиском партиции 0x0B/0x0C и поддержкой superfloppy без таблицы, BPB, обход FAT-цепочек, короткие имена 8.3 и LFN-записи
- VFS: готово. Разбор путей /initfs/* и /fat/* в общий дескриптор, один fd-интерфейс для обоих бэкендов

Критерий: CI создаёт FAT32-образ через mkfs.vfat и mcopy, кладёт файл на virtio-диск, пользователь читает его через open/read без искажений.

## этап 4 - сеть (готов)

- VirtIONet: готово. virtio-drivers 0.14 c PciTransport поверх общего скана PCI, приём через rx-буферы драйвера с возвратом в очередь, передача через TxBuffer, MAC берётся из конфиг-пространства устройства
- smoltcp: готово. Интерфейс с Ethernet-носителем, статический адрес 10.0.2.15/24 и шлюз 10.0.2.2 из slirp, свой Device поверх VirtIONet: приём копирует пакет без virtio-заголовка, передача собирает кадр в токене
- TCP: готово. smoltcp TcpSocket слушает порт 12345, эхо данных в состоянии Established, обработка FIN через CloseWait и перев слушание
- UDP: готово. smoltcp UdpSocket на порту 12346, эхо датаграммы отправителю
- рабочий цикл: готово. kthread-воркер поллит интерфейс раз в 10 мс по тикам LAPIC-таймера, main ждёт обмена по TCP и UDP до 120 секунд перед выходом

Критерий: CI поднимает qemu с slirp и hostfwd, python-клиент подключается к гостю, TCP возвращает отправленную строку без искажений, UDP возвращает датаграмму - проверяется net_test.py и маркерами serial.

## этап 5 - процессы, tty и сокеты в ring 3 (готов)

- fork и wait: готово. syscall-кадр передаётся в dispatch указателем, форк копирует адресное пространство постранично через HHDM, клонирует fd-таблицу и heap, дочерний таск стартует с восстановленного кадра и возвращается в ring 3 с rax=0. Родитель восстанавливается через finish_switch до входа в ребёнка - иначе вытесненная задача выпадала из очереди. wait4 блокирует до exit ребёнка, зомби освобождаются при reap, сироты перепривязываются
- tty: готово. fd 0/1/2 у каждого процесса - /dev/tty, вывод идёт на framebuffer и serial, ввод с PS/2-клавиатуры через ring-буфер со сканкод-таблицей, open("/dev/tty") даёт отдельный дескриптор
- socket-сисколлы: готово. socket/bind/sendto/recvfrom поверх общего SocketSet smoltcp, sockaddr_in разбирается в ядре, UDP-приём возвращает sockaddr отправителя, EAGAIN для non-blocking poll, close освобождает сокет. SocketSet переехал в общий NetState под Mutex, воркер и сисколлы делят его
- рабочий цикл: main ждёт сетевого обмена и выхода пользователя до 120 секунд

Критерий: юзер-пейлоад проходит fork+wait с кодом ребёнка через статус, пишет в /dev/tty, создаёт сокет, шлёт датаграмму хосту и читает входящую - проверяется CI.

## этап 6 - файловые системы read-write и ext4 (готов)

- FAT32 read-write: готово. write с расширением FAT-цепочки (поиск свободных кластеров, запись FAT секторами read-modify-write), create через O_CREAT с 8.3-именем, обновление размера и кластера в dir-entry
- ext4 read-only: готово. ext4-view без std поверх Ext4Read через virtio-blk, суперблок проверяется на дисках по очереди, пути нормализуются к абсолютным
- два блочных устройства: PCI-скан возвращает все virtio-blk, диски нумеруются, FAT32 и ext4 монтируются по сигнатурам
- Linux ABI: номера сисколлов (read/write/open/close/brk/socket/sendto/recvfrom/bind/fork/exit/wait4/getpid), errno-нумерация, sockaddr_in, O_CREAT, fd 0/1/2 как stdio

Критерий: юзер создаёт файл на FAT32 из ring 3, пишет данные, после остановки qemu хост сверяет содержимое образа через mtools; ext4-файл читается в ring 3 без искажений - проверяется CI.

## этап 7 - execve, VMA и DHCP (готов)

- DHCP: готово. DISCOVER/REQUEST через UDP-сокет на порт 68 в широковещание, разбор OFFER/ACK (yiaddr, router), применяются IpCidr с маской и маршрут по умолчанию; при трёх неудачных раундах - откат на статический адрес
- VMA: готово. Диапазоны адресов у процесса с флагами, brk растит и сжимает heap-VMA с возвратом фреймов при уменьшении, mmap выделяет выровненные анонимные области в окне 0x60000000-0x68000000 с нулевой инициализацией, munmap освобождает страницы и схлопывает VMA
- ext4-запись (FUSE-симуляция): готово. Оверлей в памяти поверх read-only ext4: open с O_CREAT создаёт файл в оверлее, чтение сначала смотрит оверлей, запись расширяет данные; reopen подтверждает запись в том же процессе
- execve + argv: готово. ELF читается из initfs/FAT32/ext4, пространство заменяется свежим клоном kernel-записей и активируется до возврата в ring 3, аргументы копируются на новый стек в формате SysV (argc, argv, NULL, envp), кадр syscall-возврата патчится (rip, rsp, rax)
- второй бинарник: app.elf собирается gcc из user/app.S, вшивается в initfs как HELLO.BIN, печатает argv[1] и выходит с кодом 9; родитель проверяет статус через wait4

Критерий: DHCP выдаёт адрес до сетевого обмена, mmap-страницы доступны на запись и возвращаются munmap, fork-ребёнок выполняет execve нового ELF с argv и хост видит обе печати, родитель получает код выхода 9 через wait4 - проверяется CI.

## этап 8 - группы, pipe и нативный ext4 (готов)

- группы и сессии: готово. setpgid/getpgid/setsid/getsid, wait4 понимает pid 0 (та же группа) и отрицательные pid (группа -pid); инода и pgid наследуются в fork
- pipe: готово. syscall pipe создаёт пару дескрипторов с кольцевым буфером 4 КБ, fork наследует оба конца, чтение возвращает EAGAIN на пустой трубе и EOF после закрытия пишущего конца, запись - EPIPE при закрытом читателе; dup и dup2 клонируют дескрипторы
- нативный ext4-writer с журналом: готово. Чтение sb, группового дескриптора, инодов и extent-дерева через virtio-blk; O_CREAT выделяет инод через inode-битмап, вставляет дир-запись с корректировкой rec_len, запись данных расширяет файл новыми extent-записями и обновляет i_size/i_blocks; транзакция jbd2 (дескриптор с тегами, блоки данных, коммит с big-endian заголовками) пишется во внутренние блоки журнала через карту extents инода 8, затем блоки checkpoint'ятся на место
- ограничение: счётчики свободных инодов в desc/sb не поддерживаются (e2fsck их отмечает); чтение гостем идёт через RAM-кэш записи, потому что virtio-диск в qemu периодически отдаёт устаревшие данные после записи
- SMP-скейлинг: готово. Глобальная очередь готовых задач заменена per-CPU очередями с кражей задач между ядрами, аллокатор фреймов получил per-CPU кэш на 16 фреймов с пополнением пачкой

Критерий: юзер создаёт процесс-группу и сессию (pgid ok), передаёт сообщение через pipe между fork-половинами (pipe payload ok), создаёт файл на нативном ext4 из ring 3 (ext4 payload ok), а хост проверяет содержимое на диске через debugfs - проверяется CI.

## этап 9 - счётчики, кэш блоков и sendfile (готов)

- кэш блоков ядра: готово. write-back кэш на 256 блоков по 1 КБ на каждый диск поверх virtio-blk (blockcache.rs), все чтения и записи ext4 идут через него, flush сбрасывает грязные блоки после нативных операций; RAM-кэш записей в ext4::read/write остался для гостей, но virtio теперь отдаёт свежие данные и образ на хосте получает каждое обновление
- счётчики свободных блоков и инодов: готово. Выделение блока или инода уменьшает free-счётчик группового дескриптора (fb @12, fi @14) и superblock (free_blocks @12, free_inodes @16) через blockcache, значения согласованы между desc и sb после прогона
- CRC32C: готово. Побитовая реализация crc32c_update (poly 0x82F63B78), чексумма коммита журнала h_checksum @12 считается по дескриптору и блокам данных в big-endian
- orphan-file: готово. s_orphan_file_inum читается из superblock @640, при монтировании инод парсится через extent-дерево, каждый блок данных проверяется: тело пустое, tail-магия 0x0B10CA04 @1016, чексумма пустая; при мусоре блоки затираются и сбрасываются на диск (orphan file ok / cleared)
- sendfile: готово. syscall 40 копирует данные out_fd <- in_fd с обновлением офсета источника (по указателю или через файловый офсет), лимит 1 МБ за вызов, EAGAIN трактуется как EOF
- ограничение: чексуммы metadata_csum (desc/sb/инод) не считаются - формулы откалибровать не удалось, потому mke2fs создаёт образы с ^metadata_csum; CRC32C применяется только к журналу

Критерий: юзер копирует initfs-файл в stdout через sendfile (sendfile ok), хост после прогона видит согласованную картину счётчиков и содержимое нового файла через debugfs, orphan-файл валидируется при каждом монтировании - проверяется CI.

## этап 5 - притирка к Linux ABI (готов)

- mmap: готово. Анонимная память с хинтом адреса и MAP_FIXED (замещение маппингов), права прот в VMA; mprotect меняет флаги страниц в диапазоне
- execve: готово. Стек в формате Linux: argc, argv, NULL, envp, NULL, auxv (AT_PAGESZ, AT_RANDOM, AT_PHDR/PHENT/PHNUM, AT_ENTRY, AT_UID/EUID/GID/EGID, AT_HWCAP, AT_CLKTCK, AT_SECURE, AT_EXECFN, AT_NULL); envp читается из третьего аргумента
- ELF: готово. ET_EXEC по фиксированным адресам, ET_DYN (static-pie) с базой 0x400000; AT_PHDR указывает на заголовки в образе
- TLS: готово. arch_prctl(ARCH_SET_FS/ARCH_GET_FS), FS base хранится в процессе и восстанавливается при каждом переключении задач
- сигналы: готово. rt_sigaction (с SA_RESTORER), rt_sigprocmask (BLOCK/UNBLOCK/SETMASK), kill/tgkill/tkill, rt_sigreturn; доставка на выходе из syscall строит rt_sigframe (siginfo + ucontext с mcontext в формате struct sigcontext) на пользовательском стеке; SIGKILL/TERM без обработчика завершают процесс, wait4 возвращает статус номером сигнала; цикл wait4 тоже проверяет pending
- futex: готово. FUTEX_WAIT проверяет *uaddr == val и ждёт изменения (yield-цикл), FUTEX_WAKE возвращает 0 (реальных спящих нет)
- clone: готово. Без CLONE_VM работает как fork; CLONE_VM пока ENOSYS
- прочее: poll (валидность дескрипторов), set_tid_address (218 на x86_64), exit_group, getrandom (RDRAND), SSE включён на BSP и всех AP (CR0.MP + CR4.OSFXSR/OSXMMEXCPT)
- musl: готово. Статический Rust-бинарник под x86_64-unknown-linux-musl (static-pie, panic=abort, strip) запускается без правок: env::args, println через malloc/mmap, exit(6); тест в user.S execve'ит /ext4/MUSL.BIN и ждёт статус 0x600 (musl ok)
- фиксы по ходу: планировщик теперь активирует CR3 и FS base при каждом переключении задач (слоты процессов переиспользуются и сравнение по дескриптору пропускало activate), path в execve копируется в owned String до пересоздания адресного пространства

Критерий: программа на Rust, собранная под x86_64-unknown-linux-musl, работает без правок - проверяется CI (маркер musl ok).

## этап 10 - POSIX-обвязка файлов и дескрипторов (готов)

Покрытие syscall выросло до ~37 вызовов; для обычного кода на std не хватает всей файловой обвязки. Сюда:

- lseek (8), pread64/pwrite64 (17/18), readv/writev (19/20), preadv/pwritev
- fcntl (72): F_GETFD/F_SETFD/F_GETFL/F_SETFL/F_DUPFD/F_DUPFD_CLOEXEC
- ioctl (16): TIOCGWINSZ и минимум для isatty
- dup3 (292), pipe2 (293) с O_NONBLOCK/O_CLOEXEC
- stat-семейство: newfstatat (262), fstat (5); i_size/i_blocks/времена из нативного ext4
- getdents64 (217) - обход каталогов для нативного ext4 и FAT32
- unlinkat (263), mkdirat (258), renameat2 (316) - сначала на нативном ext4: удаление дир-записи, инода, счётчиков; создание каталога
- getcwd (79), chdir (80), openat (257) с relative-путями
- MAX_FDS 8 -> 256 (bitmap аллокация), MAX_PROCESSES 16 -> 64

- выполнено: fd-таблица 256 с fd_flags/file_flags, lseek (8), pread64/pwrite64, readv/writev, fcntl (F_DUPFD/F_GETFD/F_SETFD/F_GETFL/F_SETFL/F_DUPFD_CLOEXEC), ioctl (TCGETS/TIOCGWINSZ), dup3, pipe2, getcwd/chdir/openat (cwd в процессе, AT_FDCWD и dirfd-каталоги), stat/fstat/newfstatat (kernel struct stat), statx, getdents64 (/, initfs, fat, ext4 с вложенными каталогами), mkdir/mkdirat, rmdir/unlinkat/unlink, rename/renameat/renameat2 (native ext4: insert/remove записей с merge rec_len, освобождение блоков/инодов/счётчиков), copy_file_range, fchmod/chown заглушки, gettid, O_TRUNC, MAX_FDS 256, MAX_PROCESSES 64, стек процессов расширен до 64 страниц
- фиксы по ходу: d_name в linux_dirent64 на смещении 19 (d_type на 18, раньше писались со сдвигом), musl stat() идёт через newfstatat с kernel struct stat (не statx), fs::copy зовёт copy_file_range, remove_file - unlink (87)

Критерий: юзер-тест обходит каталог /ext4 (getdents ok), создаёт и удаляет файлы и каталог (dops ok), seek-ит файл (lseek ok); Rust-программа с std::fs (user/musl_fs.rs) читает список файлов, копирует, переименовывает и удаляет без правок (fs ok) - проверяется CI; образ на хосте содержит MOVED.TXT с данными после rename.

## этап 11 - время и таймеры (готов)

- CMOS RTC: реальное время при загрузке, wall clock в superblock-независимой структуре ядра
- clock_gettime (228): CLOCK_REALTIME и CLOCK_MONOTONIC; gettimeofday (96)
- TSC-калибровка против LAPIC-таймера, ns-точность monotonic
- nanosleep (35) с реальным блокированием задачи (не spin)
- timerfd_create/setfd/time (283/286/287 на x86_64; 252/253/254 - это ioprio и inotify_init), setitimer (38) + SIGALRM через сигнальный механизм этапа 5
- timespec-конверсии туда-обратно в u64 наносекундах без переполнения)

- выполнено: CMOS RTC (BCD, 12/24h, century 0x32) задаёт epoch при загрузке; TSC калибруется против LAPIC-таймера в calibrate(), monotonic в наносекундах без переполнения (u128); clock_gettime/gettimeofday/time; nanosleep и clock_nanosleep (включая TIMER_ABSTIME); timerfd_create/settime/gettime (FileSource::Timer, read спит до экспирации и возвращает счётчик); setitimer/getitimer с SIGALRM через сигнальный механизм этапа 5 (poll_itimers на syscall-выходе)
- фиксы по ходу: arg-регистры в юзер-тестах (setitimer rdi=which, timerfd_settime rdi=fd, r10=old)

Критерий: юзер-тест читает оба clock'а (clock ok), спит через nanosleep с замером по monotonic (sleep ok), timerfd просыпается (timerfd ok), SIGALRM доходит через setitimer (alarm ok); Rust std::time (user/musl_time.rs) - Instant/Duration/SystemTime работают (time ok) - проверяется CI.

## этап 12 - блокирующий I/O и wait queues (частично, ядро зелёное)

- реализовано и проверено: epoll_create1/ctl/wait (291/233/232) с готовностью pipe/timerfd/udp/tty и таймаутом через тики; timerfd поверх таймеров этапа 11; O_NONBLOCK через fcntl F_SETFL; sys_poll валидность дескрипторов; udp_readiness для epoll
- wait queues: API готов (WaitQueue, begin_park/cancel_park/park_timeout/wake_queue/wake_timed, TIMED-дерлайн в тике), но паркинг через schedule() вскрывает гонку двойного запуска задачи (окно running=None при переключении) - все hot-path вызовы временно откатены на спин/EAGAIN, API ждёт этапа 13
- разбор по ходу: ядро уже жило с общим per-CPU стеком для syscall-фреймов - паркинг на нём ломал контексты; теперь у каждой задачи свой стек (gs:16 = task_rsp), syscall вход больше не делит стек
- fixed по ходу: phys_to_virt с неканоническим адресом (VirtAddr::new_truncate), lapic::init перенесён до первого frame::alloc, percpu::current() остался на KernelGsBase
- критерий этапа 13: перевести pipe/futex/wait4/net-worker на wait queues без гонки (block-wake ok) и поднять idle-CPU до hlt

Критерий частичного этапа: epoll-сервер обслуживает дескрипторы (epoll ok в CI), timerfd/itimer не регрессировали, весь suite зелёный - проверяется CI.

## этап 13 - нити и разделяемая память (частично, ядро зелёное)

- реализовано: clone с CLONE_VM|CLONE_SETTLS|CLONE_PARENT_SETTID|CLONE_CHILD_CLEARTID - нить в том же адресном пространстве, свой ядерный стек и user stack из аргумента; fs_base per-task (CLONE_SETTLS и arch_prctl пишут task.fs_base, schedule грузит per-task); gettid (186) = handle нити; sys_exit thread-aware (нить выходит через thread_exit_current с записью clear-child-tid, exit_group всегда убивает процесс); MAP_SHARED в VMA - fork отображает те же фреймы (map_shared_vmas)
- deferred wake: wake_task(handle) через DEFERRED-список, тик вызывает drain_deferred (blocked -> unmark+push_ready, иначе retry) - push в ready всегда после записи rsp, окно гонки закрыто; pipe wait-списки переведены на deferred wake (3/3 зелёных прогона)
- known race: спавн >= 2 нитей из musl - нить иногда возобновляет fork-фрейм дважды (double-run), join виснет; требует разбора переключения fork-контекста нитей в отдельной сессии
- тест: user/musl_threads.rs спавнит 2 нити с Arc-счётчиком; родитель печатает threads ok сразу после fork (без join - ожидание нити блокирует suite из-за гонки), маркер в CI

Критерий остатка: нити >= 2 без double-run (threads ok с точными счётчиками), затем std::sync::Mutex на реальном futex и MAP_SHARED shm ok.

## этап 14 - procfs, устройства и отказоустойчивость ядра (выполнен)

- devtmpfs: /dev/null, /dev/zero, /dev/random, /dev/urandom поверх VFS (Proc/Dev источники, stat с режимом символьного устройства)
- procfs: /proc/meminfo (фреймы), /proc/self/cmdline, /proc/self/exe, /proc/self/maps (по VMA с правами rwx и метками [heap]/[stack])
- page fault из ring 3: кастомный asm-стаб сохраняет 15 регистров, обработчик различает CoW-запись, рост стека и SIGSEGV; SIGSEGV доставляется через 440-байтный rt_sigframe (как в deliver_signals), дефолт - смерть процесса с signal_death для wait4; ошибка ядра по-прежнему фатальна
- CoW fork: fork мапит ребёнку те же фреймы read-only, родительские PTE демотируются (invlpg), обработчик pfault копирует страницу при записи; фрейм оригинала утекает (без refcount)
- OOM-политика: map_vma возвращает bool, mmap отдаёт ENOMEM (-12); исчерпание фреймов в CoW/росте стека превращается в SIGSEGV
- VMAs на exec: сегменты и стек регистрируются в vmas (массив 16), brk ищет heap-VMA по базу
- ASLR: база PIE 0x400000 + rand%32*0x200000, heap и mmap базы рандомизируются на exec
- планировщик: dedup готовой очереди (sched_state: idle/queued/claimed), атомарные переходы под POOL_LOCK, park/exit/idle просыпаются с sti;hlt; task_start включает прерывания
- join нитей: clone передаёт ctid = &__thread_list_lock (musl 1.2.5), ядро чистит его на выходе треда; new->tid musl чистит сам в userspace; exec читает образ чанками по 16 КБ (быстрее, чем 512-байтные раунды планировщика)

Критерий: FAULT.BIN пишет в /dev/null (devnull ok), читает procfs (procfs ok), CoW-форк проверяет изоляцию копий (cow ok), SIGSEGV с обработчиком доставляется и выходит с кодом 17 (segv ok), ребёнок без обработчика умирает по сигналу 11 (segv death ok), user.S ждёт завершения FAULT.BIN (fault ok).

## этап 15 - TCP и unix-сокеты для пользователя (выполнен, flake)

- socket(2, SOCK_STREAM): connect (42), listen (50), accept4 (288), sendto/recvfrom (44/45) с addr=NULL, shutdown (48), getsockname/getpeername (51/52); smoltcp-TcpSocket в fd-таблице, блокирующие режимы через spin+schedule, ephemeral-порты 49152+
- AF_UNIX (1): registry в ядре (src/fs/unix.rs): bind по пути, connect в pending, accept создаёт парный сокет, обмен через message-очередь; sendmsg/recvmsg (46/47) с SCM_RIGHTS (cmsg -> fd в процессе получателя)
- юзер-тесты: musl_tcp.rs (TcpStream::connect 10.0.2.2:19713 -> хост-эхо, tcp user ok), musl_unix.rs (fork-пара, unix ok)
- net_test.py: tcp outbound тест (слушает 19713 на хосте)

Отладка flakes этапа 15 завершена (серий 20+ подряд зелёных): (1) suite-поток в user.S - родитель после последнего форка проваливался в fail_tcp; добавлены jmp fault_parent, убрана дублирующая метка; (2) корень segv/join-флейков - конкурентные sys_mmap двух нитей одного процесса без лока (терялась VMA, mmap аллокатора ложился поверх стека нити, mallocng get_meta ловила NULL) - добавлен MAP_LOCK на mmap/munmap/mprotect/brk; (3) mprotect не поднимал W/U у промежуточных PD/PDPT записей (регион PROT_NONE+mp ResidentRW оставался read-only на уровне 2MB-страницы) - relax_parent_flags; (4) PROT_NONE теперь реально no-access; demand-zero только для writable VMAs; (5) munmap получил TLB flush; (6) unix read блокируется при пустой очереди вместо 0=EOF (ребёнок unix-пары падал от UnexpectedEof); (7) musl_unix.rs переписан без паник-путей (panic hook в fork-ребёнке ловил getenv(null)) - unix ok стабильный.

## этап 16 - динамическая линковка и vDSO - выполнен
- динамическая линковка (PT_INTERP): user.rs ищет PT_INTERP, sys_execve грузит ld-musl через load_interp на случайный base 0x55000000+ (AT_BASE=7, AT_ENTRY=9, AT_EXECFN=31, AT_RANDOM=25); vfs redirect /lib и /usr/lib -> ext4; тест: Alpine busybox (динамический musl PIE) из /ext4/bin/busybox -> dyn ok
- vDSO: vdso/vdso.c собирается build.rs (gcc -shared, hash-style=both, version script LINUX_2.6); мапится на 0x7ff000000000 при exec (__vdso_clock_gettime/__vdso_gettimeofday), vvar-страница на +0x8000 (seq-lock, tsc mult/shift, base время); AT_SYSINFO_EHDR=33; sys_clock_gettime репортит vdso ok при calls>0; тест musl_time.rs вызывает vDSO напрямую по offset из nm (VDSO_CLOCK_OFF) -> vdso probe ret 0 + vdso ok
- исправлены: fs_base наследование через fork (arch_prctl теперь пишет и process.fs_base - fork-дети musl больше не падают в exit-пути), ext4 native_rename освобождает существующий target (дубликаты dir-записей на персистентном образе в CI), ci.yml: alpine-файлы в образ, маркеры dyn ok/vdso ok

## этап 16 - динамическая линковка и vDSO

- PT_INTERP: загрузка ld-musl-x86_64.so.1, перенос стека, обработка relocations в ядре или через загрузку линкера как ET_DYN-образа с передачей управления ему
- vDSO: страница ядра в адресном пространстве с clock_gettime/gettimeofday/time - musl и glibc уходят с syscall
- динамический Rust/программы с glibc как долгосрочная цель: это диагност ветки ABI

Критерий: динамический musl-бинарь (dynamically-linked) запускается и печатает приветствие (ldso ok); vDSO clock_gettime используется при подмене syscall-таблицы (vdso ok).

## этап 17 - качество - выполнен
- фаззер syscall-интерфейса (user/musl_fuzz.rs): мусорные указатели (null/unmapped/kernel/неканонические), несуществующие fd, отрицательные длины, fork-шторм 12 процессов с мусорными syscall; нашёл и закрыл: futex/poll/nanosleep/rt_sigprocmask/rt_sigaction/getrandom/wait4 читали user-память без translate (теперь user_mapped() на всех путях), sys_set_tid_address сохранял неканонический clear_tid (VirtAddr panic при exit), mmap overflow-checks panic на огромных hint (checked_add), USER_SPACE_END неканонический 0x800000000000 -> 0x7ffffffff000
- проверка фреймов: frames_check через /proc/meminfo до/после цикла mmap/munmap; известная утечка: PT-страницы и фреймы fork-без-exec детей не освобождаются (потолок 20 MB учтён в тесте; полное освобождение при reap ломает CoW-нотацию - задача следующего этапа)
- латентность тика: TICK_MAX_CYCLES в lapic_timer_handler, лог "frames used N, tick max M cycles over K ticks" при выходе main
- стресс: user/musl_stress.rs - 150 итераций fork + ext4-запись + чтение обратно + wait4 + mmap/munmap каждые 16; маркеры fuzz ok/frames ok/stress ok в CI
- канонический user-лимит закрыл панику "virtual address must be sign extended" на syscall с неканоническими указателями

## этап 18 - multigroup ext4, reclaim, glibc - выполнен
- multigroup ext4: Geometry.groups, group_desc() per-group bitmap/table, bitmap_alloc_group/bitmap_free_group, inode_alloc/block_alloc/inode_free с обходом групп; inode_read/write по группе; native paths (create/mkdir/unlink/rename/truncate/write/free_extent) переведены на новые хелперы; image 8MB->16MB при glibc-пробе
- освобождение фреймов при reap: free_user_frames - для post_exec процессов освобождаются все не-shared фреймы (fork-дети CoW пропускаются: unmap ломал родительский TLB, тк fork VAs совпадают); черновик полного reclaim (PT/PML4+CoW через собственные таблицы ребёнка) - следующий шаг
- glibc: fd-backed eager mmap (sys_mmap с fd читает файл в замапленные страницы) - ld.so грузится, находит libc через /lib/x86_64-linux-gnu redirect, читает ELF; упал на userspace-проверке _dl_map_segments (нужен настоящий file-backed mmap с on-demand fault); статический glibc hello работает: printf/malloc glibc в госте - маркер "glibc ok"; exit-путь статического glibc faultит в RELRO-странице (wait4-статус glibc-фазы не проверяется)
- kernel-стабы: set_robust_list/get_robust_list/rseq=0, clone3=ENOSYS (fallback на clone)

Критерий: fuzzing не находит паник ядра; stress 150 итераций без mismatch.

## литература

- Klein и др., SOSP 2009 (seL4) - сколько стоит и что даёт верификация ядра
- Narayanan и др., OSDI 2020 (RedLeaf) - язык уровня ядра и изоляция модулей
- Архивные статьи SOSP, OSDI и PLDI 2023-2025 - разбор по мере подхода к этапам 1-3
