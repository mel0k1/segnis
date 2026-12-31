# Системные вызовы

Реализовано около 37 вызовов x86_64-таблицы; план расширения покрытия - этапы 10-16 в [ROADMAP.md](../ROADMAP.md).

Конвенция Linux ABI: номер в RAX, аргументы RDI/RSI/RDX/R10/R8/R9,
результат в RAX. Ошибка возвращается отрицательным errno (`-EBADF` и т.д.).

Синтаксис: `номер имя(args) -> результат`.

## Файлы и память

Реализовано в этапе 10: lseek/pread64/pwrite64/readv/writev, fcntl, ioctl (TIOCGWINSZ/TCGETS), dup3/pipe2, getcwd/chdir/openat с cwd в процессе, stat/fstat/newfstatat (kernel struct stat) и statx, getdents64 (каталоги ext4/FAT32/initfs/корень), mkdir/mkdirat/rmdir/unlinkat/unlink, rename/renameat/renameat2, copy_file_range, fchmod/chown-заглушки, gettid, unlink (87).

| Номер | Имя | Поведение |
|---|---|---|
| 0 | `read(fd, buf, count)` | чтение из fd; pipe без данных возвращает EAGAIN |
| 1 | `write(fd, buf, count)` | запись в fd |
| 2 | `open(path, flags)` | O_CREAT (0x40) создаёт файл; пути `/initfs/*`, `/fat/*`, `/ext4/*`, `/dev/tty` |
| 3 | `close(fd)` | закрытие |
| 9 | `mmap(addr, len, prot, flags)` | анонимная память; addr=0 или хинт — аллокатор ищет место в области `0x6000_0000..0x6800_0000`; MAP_FIXED замещает существующие маппинги |
| 10 | `mprotect(addr, len, prot)` | смена прав страниц в диапазоне |
| 11 | `munmap(addr, len)` | снятие маппинга, освобождение фреймов |
| 12 | `brk(addr)` | heap поверх VMA `0x5000_0000..0x5800_0000`; addr=0 возвращает текущую границу |
| 4 | `stat(path, buf)` | kernel struct stat |
| 5 | `fstat(fd, buf)` | по дескриптору |
| 8 | `lseek(fd, off, whence)` | SEEK_SET/CUR/END; ESPIPE для tty/pipe/сокетов |
| 17 | `pread64(fd, buf, len, off)` | чтение по офсету без сдвига |
| 18 | `pwrite64(fd, buf, len, off)` | запись по офсету |
| 19 | `readv(fd, iov, cnt)` | векторное чтение |
| 20 | `writev(fd, iov, cnt)` | векторная запись |
| 40 | `sendfile(out, in, offset*, count)` | копирование out <- in; офсет источника по указателю или файловый офсет; лимит 1 МБ; EAGAIN трактуется как EOF |
| 72 | `fcntl(fd, cmd, arg)` | F_DUPFD/F_GETFD/F_SETFD/F_GETFL/F_SETFL/F_DUPFD_CLOEXEC |
| 79 | `getcwd(buf, size)` | текущий каталог процесса |
| 80 | `chdir(path)` | смена каталога (только существующие каталоги) |
| 82 | `rename(old, new)` | нативный ext4 |
| 83 | `mkdir(path, mode)` | нативный ext4: инод, блок с . и .., дир-запись |
| 84 | `rmdir(path)` | проверка пустоты, освобождение блока и инода |
| 86/87 | `unlink(path)` | удаление записи, блоков, инода и счётчиков |
| 16 | `ioctl(fd, cmd, arg)` | TIOCGWINSZ и TCGETS для tty, ENOTTY остальным |
| 217 | `getdents64(fd, buf, len)` | обход каталогов: /, initfs, fat, ext4 с вложенными каталогами |
| 257 | `openat(dirfd, path, flags)` | AT_FDCWD и dirfd на каталог |
| 258 | `mkdirat(dirfd, path, mode)` | mkdir с dirfd |
| 262 | `newfstatat(dirfd, path, buf, flags)` | stat-семейство, AT_EMPTY_PATH |
| 263 | `unlinkat(dirfd, path, flags)` | AT_REMOVEDIR |
| 264/316 | `renameat/renameat2` | перенос записи между каталогами |
| 292 | `dup3(old, new, flags)` | dup2 с O_CLOEXEC |
| 293 | `pipe2(fds, flags)` | pipe с O_NONBLOCK |
| 326 | `copy_file_range(in, off*, out, off*, len, f)` | копирование между fd с офсетами |
| 332 | `statx(dirfd, path, flags, mask, buf)` | полная statx-структура |
| 22 | `pipe(fds[2])` | пара дескрипторов, буфер 4 КБ, наследуется fork'ом |
| 32 | `dup(fd)` | клон дескриптора |
| 33 | `dup2(old, new)` | клон в конкретный слот |

## Процессы

| Номер | Имя | Поведение |
|---|---|---|
| 39 | `getpid()` | pid |
| 56 | `clone(flags, stack, ...)` | без CLONE_VM работает как fork; CLONE_VM пока ENOSYS |
| 57 | `fork()` | fork с наследованием fd/VMA/pgid |
| 59 | `execve(path, argv, envp)` | смена образа; стек строится как в Linux: argc, argv, NULL, envp, NULL, auxv (AT_PAGESZ, AT_RANDOM, AT_PHDR/PHENT/PHNUM, AT_ENTRY, AT_UID/EUID/GID/EGID, AT_SECURE, AT_EXECFN, AT_NULL) |
| 60 | `exit(code)` | завершение задачи; статус для wait4 = code << 8 |
| 231 | `exit_group(code)` | то же, что exit |
| 61 | `wait4(pid, status*)` | pid=0 — та же группа, pid<-1 — группа -pid; статус в стиле Linux (exit: code<<8, сигнал: номер сигнала) |
| 218 | `set_tid_address(ptr)` | tid (= pid) |
| 109 | `setpgid(pid, pgid)` | создание/перенос процесс-группы |
| 113 | `setsid()` | новая сессия |
| 132 | `getpgid(pid)` | группа процесса |
| 147 | `getsid(pid)` | сессия процесса |

## Сигналы

| Номер | Имя | Поведение |
|---|---|---|
| 13 | `rt_sigaction(sig, act*, oldact*, size)` | установка обработчика; SA_RESTORER (0x04000000) требует restorer в act->sa_restorer |
| 14 | `rt_sigprocmask(how, set*, oldset*, size)` | SIG_BLOCK=0, SIG_UNBLOCK=1, SIG_SETMASK=2 |
| 15 | `rt_sigreturn()` | возврат из обработчика; кадр на стеке в формате Linux (rt_sigframe: pretcode, siginfo 128 байт, ucontext) |
| 62 | `kill(pid, sig)` | постановка сигнала процессу; SIGKILL/SIGTERM без обработчика завершают процесс со статусом sig |

Доставка: на выходе из syscall при `pending & !blocked` ядро строит
`rt_sigframe` на пользовательском стеке (siginfo, ucontext с mcontext в
формате Linux `struct sigcontext`) и ставит RIP=обработчик, RDI=номер сигнала,
RSI=siginfo, RDX=ucontext. Возврат через restorer и `rt_sigreturn`.

SIGKILL (9) игнорирует обработчики и маску. Доставка проверяется в точке
возврата из syscall; сигналы, отправленные процессу в момент, когда он
исполняется на другом CPU, обрабатываются при его следующем syscall.

## Сеть

| Номер | Имя | Поведение |
|---|---|---|
| 41 | `socket(domain, type)` | только AF_INET (2) + SOCK_DGRAM (2); TCP-сокеты создаёт ядро само (эхо/листенер 12345) |
| 44 | `sendto(fd, buf, len, addr*, addrlen)` | UDP-посылка sockaddr_in |
| 45 | `recvfrom(fd, buf, len, addr*, addrlen*)` | UDP-приём, адрес пишется в sockaddr_in |
| 49 | `bind(fd, addr*, len)` | привязка UDP-порта |

## Прочее

| Номер | Имя | Поведение |
|---|---|---|
| 7 | `poll(fds, nfds, timeout)` | проверка валидности дескрипторов (POLLNVAL для битых), готовность не отслеживается |
| 131 | `tgkill(tgid, tid, sig)` | сигнал процессу по tid |
| 200 | `tkill(tid, sig)` | сигнал процессу по tid |

## Время

| Номер | Имя | Поведение |
|---|---|---|
| 35 | `nanosleep(req, rem)` | пауза через TSC-monotonic, rem обнуляется |
| 36 | `getitimer(which, cur*)` | состояние itimerspec |
| 38 | `setitimer(which, new*, old*)` | ITIMER_REAL -> SIGALRM (проверка на syscall-выходе), VIRTUAL/PROF хранятся |
| 96 | `gettimeofday(tv, tz)` | realtime от CMOS RTC + monotonic |
| 201 | `time(t*)` | эпоха в секундах |
| 228 | `clock_gettime(clk, ts*)` | CLOCK_REALTIME (0), CLOCK_MONOTONIC (1), BOOTTIME (7) и coarse |
| 230 | `clock_nanosleep(clk, flags, req, rem)` | относительный и TIMER_ABSTIME |
| 283 | `timerfd_create(clk, flags)` | таймер в fd-таблице (FileSource::Timer) |
| 286 | `timerfd_settime(fd, flags, new*, old*)` | завод/сброс, одноразовый и периодический |
| 287 | `timerfd_gettime(fd, cur*)` | остаток и интервал |

Время: CMOS RTC (BCD, порт 0x70/0x71) задаёт epoch при загрузке; monotonic -
TSC, калиброванный против LAPIC-таймера в calibrate(); realtime = epoch +
monotonic. nanosleep и timerfd-чтение - TSC-спин до цели.

## Случайность и TLS

| Номер | Имя | Поведение |
|---|---|---|
| 158 | `arch_prctl(code, addr)` | ARCH_SET_FS (0x1002) ставит FS base для TLS (сохраняется per-process), ARCH_GET_FS (0x1003) читает |
| 202 | `futex(uaddr, op, val)` | FUTEX_WAIT=0 проверяет *uaddr == val и ждёт изменения (yield-цикл), FUTEX_WAKE=1 возвращает число разбуженных |
| 318 | `getrandom(buf, len, flags)` | RDRAND, при отсутствии — xorshift от LAPIC-таймера |

## Не поддерживается

- файловые mmap (только анонимные), MAP_GROWSDOWN
- нити: clone с CLONE_VM/CLONE_THREAD, set_robust_list, rseq
- сигналы реального времени (32+), sigaltstack, SA_SIGINFO-обработчики
- ioctl, fcntl, fstat/stat, getdents, rename/unlink
- clone с CLONE_VM (нити), set_robust_list, rseq, таймерные механики poll
