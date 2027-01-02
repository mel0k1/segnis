.global _start
.text
_start:
    mov $1, %rax
    mov $1, %rdi
    lea msg(%rip), %rsi
    mov $msglen, %rdx
    syscall

    mov $39, %rax
    syscall
    cmp $1, %rax
    jne fail_pid
    mov $1, %rax
    mov $1, %rdi
    lea pid_ok(%rip), %rsi
    mov $7, %rdx
    syscall

    xor %rdi, %rdi
    mov $12, %rax
    syscall
    cmp $0x50000000, %rax
    jb fail_brk
    mov $1, %rax
    mov $1, %rdi
    lea brk_ok(%rip), %rsi
    mov $7, %rdx
    syscall

    lea hello(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_open
    mov %rax, %rbx

    lea buf(%rip), %rsi
    mov $128, %rdx
    mov %rbx, %rdi
    xor %rax, %rax
    syscall
    cmp $0, %rax
    jle fail_read
    mov %rax, %rdx
    mov $1, %rax
    mov $1, %rdi
    lea buf(%rip), %rsi
    syscall

    mov %rbx, %rdi
    mov $3, %rax
    syscall
    cmp $0, %rax
    jl fail_close
    mov $1, %rax
    mov $1, %rdi
    lea close_ok(%rip), %rsi
    mov $10, %rdx
    syscall

    lea diskpath(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_disk
    mov %rax, %rbx

    lea buf(%rip), %rsi
    mov $128, %rdx
    mov %rbx, %rdi
    xor %rax, %rax
    syscall
    cmp $0, %rax
    jle fail_disk
    mov %rax, %rdx
    mov $1, %rax
    mov $1, %rdi
    lea buf(%rip), %rsi
    syscall

    mov %rbx, %rdi
    mov $3, %rax
    syscall
    cmp $0, %rax
    jl fail_disk
    mov $1, %rax
    mov $1, %rdi
    lea disk_ok(%rip), %rsi
    mov $8, %rdx
    syscall

    lea outpath(%rip), %rdi
    mov $0x41, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_fatwrite
    mov %rax, %rbx
    mov $1, %rax
    mov %rbx, %rdi
    lea fatpayload(%rip), %rsi
    mov $17, %rdx
    syscall
    cmp $17, %rax
    jne fail_fatwrite
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    cmp $0, %rax
    jl fail_fatwrite
    mov $1, %rax
    mov $1, %rdi
    lea fat_write_ok(%rip), %rsi
    mov $14, %rdx
    syscall

    mov $0, %rdi
    mov $0x2000, %rsi
    mov $3, %rdx
    mov $0x32, %r10
    mov $-1, %r8
    xor %r9, %r9
    mov $9, %rax
    syscall
    cmp $0, %rax
    jl fail_mmap
    mov %rax, %rbx
    movb $0x41, (%rbx)
    movb $0x42, 0x1000(%rbx)
    cmpb $0x41, (%rbx)
    jne fail_mmap
    cmpb $0x42, 0x1000(%rbx)
    jne fail_mmap
    mov %rbx, %rdi
    mov $0x2000, %rsi
    mov $11, %rax
    syscall
    cmp $0, %rax
    jl fail_mmap
    mov $1, %rax
    mov $1, %rdi
    lea mmap_ok(%rip), %rsi
    mov $8, %rdx
    syscall

    lea extpath(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_ext
    mov %rax, %rbx
    xor %rax, %rax
    lea buf(%rip), %rsi
    mov $128, %rdx
    mov %rbx, %rdi
    syscall
    cmp $0, %rax
    jle fail_ext
    mov %rax, %rdx
    mov $1, %rax
    mov $1, %rdi
    lea buf(%rip), %rsi
    syscall
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    cmp $0, %rax
    jl fail_ext
    mov $1, %rax
    mov $1, %rdi
    lea ext_read_ok(%rip), %rsi
    mov $13, %rdx
    syscall

    lea extnew(%rip), %rdi
    mov $0x41, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_extwrite
    mov %rax, %rbx
    mov $1, %rax
    mov $1, %rdi
    lea ck1(%rip), %rsi
    mov $3, %rdx
    syscall
    mov $1, %rax
    mov %rbx, %rdi
    lea extpayload(%rip), %rsi
    mov $16, %rdx
    syscall
    cmp $16, %rax
    jne fail_extwrite
    mov $1, %rax
    mov $1, %rdi
    lea ck2(%rip), %rsi
    mov $3, %rdx
    syscall
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    cmp $0, %rax
    jl fail_extwrite
    mov $1, %rax
    mov $1, %rdi
    lea ck3(%rip), %rsi
    mov $3, %rdx
    syscall

    lea extnew(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_extwrite
    mov %rax, %rbx
    mov $5, %rbp
ext_read_retry:
    xor %rax, %rax
    lea buf(%rip), %rsi
    mov $128, %rdx
    mov %rbx, %rdi
    syscall
    cmp $16, %rax
    jl ext_reopen
    lea buf(%rip), %rsi
    lea extpayload(%rip), %rdi
    mov $16, %rcx
verify_loop:
    mov (%rsi), %al
    cmp (%rdi), %al
    je verify_next
    jmp ext_reopen
verify_next:
    inc %rsi
    inc %rdi
    dec %rcx
    jnz verify_loop
    jmp ext_verified
ext_reopen:
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    lea extnew(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_extwrite
    mov %rax, %rbx
    mov $3000000, %rdx
ext_read_spin:
    dec %rdx
    jnz ext_read_spin
    dec %rbp
    jnz ext_read_retry
    jmp fail_extwrite
ext_verified:
    mov $1, %rax
    mov $1, %rdi
    lea ck_v1(%rip), %rsi
    mov $4, %rdx
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea ext_payload_ok(%rip), %rsi
    mov $17, %rdx
    syscall
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    cmp $0, %rax
    jl fail_extwrite
    mov $1, %rax
    mov $1, %rdi
    lea ext_write_ok(%rip), %rsi
    mov $14, %rdx
    syscall

    xor %rax, %rax
    lea buf(%rip), %rsi
    mov $64, %rdx
    xor %rdi, %rdi
    syscall
    cmp $0, %rax
    jne fail_tty
    mov $1, %rax
    mov $1, %rdi
    lea tty_read_ok(%rip), %rsi
    mov $12, %rdx
    syscall

    lea devtty(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_tty
    mov %rax, %rbx
    mov $1, %rax
    mov %rbx, %rdi
    lea tty_write_ok(%rip), %rsi
    mov $13, %rdx
    syscall
    cmp $13, %rax
    jne fail_tty
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    cmp $0, %rax
    jl fail_tty
    mov $1, %rax
    mov $1, %rdi
    lea tty_close_ok(%rip), %rsi
    mov $13, %rdx
    syscall

    mov $41, %rax
    mov $2, %rdi
    mov $2, %rsi
    xor %rdx, %rdx
    syscall
    cmp $0, %rax
    jl fail_sock
    mov %rax, %rbx

    mov $49, %rax
    mov %rbx, %rdi
    lea bindaddr(%rip), %rsi
    mov $16, %rdx
    syscall
    cmp $0, %rax
    jl fail_sock
    mov $1, %rax
    mov $1, %rdi
    lea sock_send_ok(%rip), %rsi
    mov $14, %rdx
    syscall

    mov $60, %rbp
send_retry:
    mov $44, %rax
    mov %rbx, %rdi
    lea sockmsg(%rip), %rsi
    mov $17, %rdx
    xor %r10, %r10
    lea sendaddr(%rip), %r8
    mov $16, %r9
    syscall
    cmp $17, %rax
    je send_flush
    cmp $-11, %rax
    jne fail_sock
send_flush:
    mov $3000000, %rdx
send_pause:
    dec %rdx
    jnz send_pause
    dec %rbp
    jnz send_retry

    mov $200, %rbp
recv_retry:
    mov $45, %rax
    mov %rbx, %rdi
    lea buf(%rip), %rsi
    mov $128, %rdx
    xor %r10, %r10
    lea addrbuf(%rip), %r8
    lea addrlen(%rip), %r9
    syscall
    cmp $-11, %rax
    je recv_sleep
    cmp $18, %rax
    jne fail_sock
    jmp recv_done
recv_sleep:
    mov $1000000, %rdx
recv_spin:
    dec %rdx
    jnz recv_spin
    dec %rbp
    jnz recv_retry
    mov $1, %rax
    mov $1, %rdi
    lea sock_recv_skip(%rip), %rsi
    mov $15, %rdx
    syscall
    jmp sock_close
recv_done:
    mov $1, %rax
    mov $1, %rdi
    lea buf(%rip), %rsi
    mov %rax, %rdx
    mov $1, %rax
    mov $1, %rdi
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea sock_recv_ok(%rip), %rsi
    mov $14, %rdx
    syscall
sock_close:

    mov %rbx, %rdi
    mov $3, %rax
    syscall

    mov $57, %rax
    syscall
    cmp $0, %rax
    je child_path

parent_path:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_wait
    mov status(%rip), %rcx
    cmp $0x700, %rcx
    jne fail_wait
    mov $1, %rax
    mov $1, %rdi
    lea wait_ok(%rip), %rsi
    mov $8, %rdx
    syscall

    lea msgpath(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_sendfile
    mov %rax, %rbx
    mov %rbx, %rsi
    mov $1, %rdi
    lea sendoff(%rip), %rdx
    mov $64, %r10
    mov $40, %rax
    syscall
    cmp $38, %rax
    jne fail_sendfile
    mov sendoff(%rip), %rcx
    cmp $38, %rcx
    jne fail_sendfile
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea sendfile_ok(%rip), %rsi
    mov $12, %rdx
    syscall

    lea extpath(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_lseek
    mov %rax, %rbx
    mov $2, %rdx
    xor %rsi, %rsi
    mov %rbx, %rdi
    mov $8, %rax
    syscall
    cmp $16, %rax
    jne fail_lseek
    mov $6, %rsi
    xor %rdx, %rdx
    mov %rbx, %rdi
    mov $8, %rax
    syscall
    cmp $6, %rax
    jne fail_lseek
    lea buf(%rip), %rsi
    mov $4, %rdx
    mov %rbx, %rdi
    xor %rax, %rax
    syscall
    cmp $4, %rax
    jne fail_lseek
    lea buf(%rip), %rsi
    lea lseekcheck(%rip), %rdi
    mov $4, %rcx
lseek_verify:
    mov (%rsi), %al
    cmp (%rdi), %al
    jne fail_lseek
    inc %rsi
    inc %rdi
    dec %rcx
    jnz lseek_verify
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea lseek_ok(%rip), %rsi
    mov $10, %rdx
    syscall

    lea extpath(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    mov %rax, %rbx
    lea buf(%rip), %rsi
    mov $5, %rdx
    mov $11, %r10
    mov %rbx, %rdi
    mov $17, %rax
    syscall
    cmp $5, %rax
    jne fail_lseek
    lea buf(%rip), %rsi
    lea preadcheck(%rip), %rdi
    mov $5, %rcx
pread_verify:
    mov (%rsi), %al
    cmp (%rdi), %al
    jne fail_lseek
    inc %rsi
    inc %rdi
    dec %rcx
    jnz pread_verify
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea pread_ok(%rip), %rsi
    mov $10, %rdx
    syscall

    mov $-100, %rdi
    lea statpath(%rip), %rsi
    xor %rdx, %rdx
    mov $0x7ff, %r10
    lea statbuf(%rip), %r8
    mov $332, %rax
    syscall
    cmp $0, %rax
    jl fail_stat
    mov statbuf+40(%rip), %rcx
    cmp $16, %rcx
    jne fail_stat
    mov $1, %rax
    mov $1, %rdi
    lea stat_ok(%rip), %rsi
    mov $8, %rdx
    syscall

    lea chdirpath(%rip), %rdi
    mov $80, %rax
    syscall
    cmp $0, %rax
    jl fail_cwd
    lea cwdbuf(%rip), %rdi
    mov $128, %rsi
    mov $79, %rax
    syscall
    cmp $6, %rax
    jl fail_cwd
    lea cwdbuf(%rip), %rsi
    lea cwdcheck(%rip), %rdi
    mov $6, %rcx
cwd_verify:
    mov (%rsi), %al
    cmp (%rdi), %al
    jne fail_cwd
    inc %rsi
    inc %rdi
    dec %rcx
    jnz cwd_verify
    lea statname(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_cwd
    mov %rax, %rbx
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    cmp $0, %rax
    jl fail_cwd
    mov $1, %rax
    mov $1, %rdi
    lea cwd_ok(%rip), %rsi
    mov $8, %rdx
    syscall

    xor %rdi, %rdi
    lea tspbuf(%rip), %rsi
    mov $228, %rax
    syscall
    cmp $0, %rax
    jl fail_clock
    mov tspbuf(%rip), %rcx
    cmp $1700000000, %rcx
    jl fail_clock
    mov $1, %rdi
    lea tspbuf(%rip), %rsi
    mov $228, %rax
    syscall
    cmp $0, %rax
    jl fail_clock
    mov tspbuf+8(%rip), %r12
    mov tspbuf(%rip), %r13
    mov $1, %rdi
    lea tspbuf(%rip), %rsi
    mov $228, %rax
    syscall
    cmp $0, %rax
    jl fail_clock
    mov tspbuf(%rip), %rax
    cmp %r13, %rax
    jl fail_clock
    jg clock_pass
    mov tspbuf+8(%rip), %rax
    cmp %r12, %rax
    jl fail_clock
clock_pass:
    mov $1, %rax
    mov $1, %rdi
    lea clock_ok(%rip), %rsi
    mov $10, %rdx
    syscall

    lea tspbuf(%rip), %rsi
    mov $1, %rdi
    mov $228, %rax
    syscall
    mov tspbuf+8(%rip), %r12
    mov tspbuf(%rip), %r13
    lea sleepreq(%rip), %rdi
    xor %rsi, %rsi
    mov $35, %rax
    syscall
    cmp $0, %rax
    jl fail_sleep
    lea tspbuf(%rip), %rsi
    mov $1, %rdi
    mov $228, %rax
    syscall
    mov tspbuf(%rip), %rax
    sub %r13, %rax
    imul $1000000000, %rax, %rax
    mov tspbuf+8(%rip), %rcx
    sub %r12, %rcx
    add %rcx, %rax
    cmp $150000000, %rax
    jl fail_sleep
    mov $1, %rax
    mov $1, %rdi
    lea sleep_ok(%rip), %rsi
    mov $10, %rdx
    syscall

    mov $1, %rdi
    xor %rsi, %rsi
    mov $283, %rax
    syscall
    cmp $0, %rax
    jl fail_timerfd
    mov %rax, %rbx
    mov %rbx, %rdi
    xor %rsi, %rsi
    lea tspec(%rip), %rdx
    xor %r10, %r10
    mov $286, %rax
    syscall
    cmp $0, %rax
    jl fail_timerfd
    lea tdbuf(%rip), %rsi
    mov $8, %rdx
    mov %rbx, %rdi
    xor %rax, %rax
    syscall
    cmp $8, %rax
    jl fail_timerfd
    mov tdbuf(%rip), %rcx
    cmp $1, %rcx
    jl fail_timerfd
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea timerfd_ok(%rip), %rsi
    mov $13, %rdx
    syscall

    lea sigalarmact(%rip), %rsi
    xor %rdx, %rdx
    mov $14, %rdi
    mov $8, %r10
    mov $13, %rax
    syscall
    cmp $0, %rax
    jl fail_alarm
    xor %rdi, %rdi
    lea alarmspec(%rip), %rsi
    xor %rdx, %rdx
    mov $38, %rax
    syscall
    cmp $0, %rax
    jl fail_alarm
    mov $2000000, %r14
alarm_wait:
    mov $39, %rax
    syscall
    dec %r14
    jnz alarm_wait
    xor %rdi, %rdi
    lea zerospec(%rip), %rsi
    xor %rdx, %rdx
    mov $38, %rax
    syscall

    lea extdir(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_dents
    mov %rax, %rbx
    lea dentsbuf(%rip), %rsi
    mov $512, %rdx
    mov %rbx, %rdi
    mov $217, %rax
    syscall
    cmp $0, %rax
    jle fail_dents
    lea dentsbuf(%rip), %rsi
    lea dentscheck(%rip), %rdi
    mov %rax, %r12
    mov $8, %rcx
    xor %r13, %r13
dents_scan:
    mov (%rsi), %al
    cmp (%rdi), %al
    jne dents_next
    inc %rsi
    inc %rdi
    inc %r13
    cmp $8, %r13
    je dents_found
    jmp dents_scan
dents_next:
    sub %r13, %rsi
    xor %r13, %r13
    inc %rsi
    dec %r12
    jnz dents_scan
    jmp fail_dents
dents_found:
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea dents_ok(%rip), %rsi
    mov $12, %rdx
    syscall

    lea asmdir(%rip), %rdi
    mov $0x1FF, %rsi
    mov $83, %rax
    syscall
    cmp $0, %rax
    jl fail_dops
    lea asmfile(%rip), %rdi
    mov $0x41, %rsi
    mov $2, %rax
    syscall
    cmp $0, %rax
    jl fail_dops
    mov %rax, %rbx
    mov $1, %rax
    mov %rbx, %rdi
    lea dopsdata(%rip), %rsi
    mov $11, %rdx
    syscall
    cmp $11, %rax
    jne fail_dops
    mov %rbx, %rdi
    mov $3, %rax
    syscall
    mov $-100, %rdi
    lea asmfile(%rip), %rsi
    xor %rdx, %rdx
    mov $263, %rax
    syscall
    cmp $0, %rax
    jl fail_dops
    lea asmdir(%rip), %rdi
    mov $84, %rax
    syscall
    cmp $0, %rax
    jl fail_dops
    mov $1, %rax
    mov $1, %rdi
    lea dops_ok(%rip), %rsi
    mov $9, %rdx
    syscall

    mov $0x1002, %rdi
    lea tlsbuf(%rip), %rsi
    mov $158, %rax
    syscall
    cmp $0, %rax
    jl fail_tls
    movq $77, %fs:0
    movq %fs:0, %rcx
    cmp $77, %rcx
    jne fail_tls
    mov $1, %rax
    mov $1, %rdi
    lea tls_ok(%rip), %rsi
    mov $8, %rdx
    syscall

    lea sigact(%rip), %rsi
    xor %rdx, %rdx
    mov $10, %rdi
    mov $8, %r10
    mov $13, %rax
    syscall
    cmp $0, %rax
    jl fail_sig

    mov $39, %rax
    syscall
    mov %rax, %rdi
    mov $10, %rsi
    mov $62, %rax
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea sigback_ok(%rip), %rsi
    mov $12, %rdx
    syscall

    mov $57, %rax
    syscall
    cmp $0, %rax
    je kill_child
kill_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_killsig
    mov status(%rip), %rcx
    cmp $15, %rcx
    jne fail_killsig
    mov $1, %rax
    mov $1, %rdi
    lea killsig_ok(%rip), %rsi
    mov $12, %rdx
    syscall
    jmp futex_start
kill_child:
    mov $39, %rax
    syscall
    mov %rax, %rdi
    mov $15, %rsi
    mov $62, %rax
    syscall
    mov $60, %rax
    xor %rdi, %rdi
    syscall

futex_start:
    movl $1, futval(%rip)
    lea futval(%rip), %rdi
    xor %rsi, %rsi
    mov $2, %rdx
    mov $202, %rax
    syscall
    cmp $-11, %rax
    jne fail_futex
    mov $1, %rax
    mov $1, %rdi
    lea futex_ok(%rip), %rsi
    mov $10, %rdx
    syscall

    lea tlsbuf(%rip), %rdi
    mov $16, %rsi
    xor %rdx, %rdx
    mov $318, %rax
    syscall
    cmp $16, %rax
    jne fail_rand
    mov $1, %rax
    mov $1, %rdi
    lea random_ok(%rip), %rsi
    mov $11, %rdx
    syscall

    mov $57, %rax
    syscall
    cmp $0, %rax
    je eg_child
eg_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_eg
    mov status(%rip), %rcx
    cmp $0x500, %rcx
    jne fail_eg
    mov $1, %rax
    mov $1, %rdi
    lea exitgroup_ok(%rip), %rsi
    mov $14, %rdx
    syscall

    mov $57, %rax
    syscall
    cmp $0, %rax
    je musl_child
musl_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_musl
    mov status(%rip), %rcx
    cmp $0x600, %rcx
    jne fail_musl
    mov $1, %rax
    mov $1, %rdi
    lea musl_ok(%rip), %rsi
    mov $9, %rdx
    syscall

    mov $57, %rax
    syscall
    cmp $0, %rax
    je fs_child
fs_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_fs
    mov status(%rip), %rcx
    cmp $0x600, %rcx
    jne fail_fs
    mov $1, %rax
    mov $1, %rdi
    lea fs_ok(%rip), %rsi
    mov $7, %rdx
    syscall

    mov $57, %rax
    syscall
    cmp $0, %rax
    je time_child
time_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_time
    mov status(%rip), %rcx
    cmp $0x600, %rcx
    jne fail_time

groups_start:
    mov $57, %rax
    syscall
    cmp $0, %rax
    je groups_child
groups_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_groups
    mov status(%rip), %rcx
    cmp $0xA00, %rcx
    jne fail_groups
    xor %rdi, %rdi
    mov $109, %rax
    xor %rsi, %rsi
    syscall
    cmp $0, %rax
    jl fail_groups
    mov $39, %rax
    syscall
    mov %rax, %rbx
    mov $132, %rax
    xor %rdi, %rdi
    syscall
    cmp %rbx, %rax
    jne fail_groups
    mov $1, %rax
    mov $1, %rdi
    lea groups_ok(%rip), %rsi
    mov $10, %rdx
    syscall

    mov $22, %rax
    lea pipefds2(%rip), %rdi
    syscall
    cmp $0, %rax
    jl fail_pipe
    mov pipefds2(%rip), %eax
    mov %rax, %r12
    mov pipefds2+4(%rip), %eax
    mov %rax, %r13

    mov $57, %rax
    syscall
    cmp $0, %rax
    je pipe_child
pipe_parent:
    mov $200, %rbp
pipe_recv:
    xor %rax, %rax
    lea buf(%rip), %rsi
    mov $128, %rdx
    mov %r12, %rdi
    syscall
    cmp $-11, %rax
    jne pipe_got
pipe_spin:
    mov $2000000, %rdx
pipe_wait:
    dec %rdx
    jnz pipe_wait
    dec %rbp
    jnz pipe_recv
    jmp fail_pipe
pipe_got:
    cmp $12, %rax
    jne fail_pipe
    lea buf(%rip), %rsi
    lea pipepayload(%rip), %rdi
    mov $12, %rcx
pipe_verify:
    mov (%rsi), %al
    cmp (%rdi), %al
    jne fail_pipe
    inc %rsi
    inc %rdi
    dec %rcx
    jnz pipe_verify
    mov $1, %rax
    mov $1, %rdi
    lea pipe_payload_ok(%rip), %rsi
    mov $17, %rdx
    syscall
    mov %r13, %rdi
    mov $3, %rax
    syscall
    mov %r12, %rdi
    mov $3, %rax
    syscall
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    mov $1, %rax
    mov $1, %rdi
    lea pipe_ok(%rip), %rsi
    mov $8, %rdx
    syscall
    jmp exec_start
pipe_child:
    mov $1, %rax
    mov %r13, %rdi
    lea pipepayload(%rip), %rsi
    mov $12, %rdx
    syscall
    mov %r13, %rdi
    mov $3, %rax
    syscall
    mov $60, %rax
    mov $10, %rdi
    syscall

fail_sendfile:
    mov $1, %rax
    mov $1, %rdi
    lea bad_sendfile(%rip), %rsi
    mov $13, %rdx
    syscall
    mov $60, %rax
    mov $19, %rdi
    syscall

fail_groups:
    mov $1, %rax
    mov $1, %rdi
    lea bad_groups(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $17, %rdi
    syscall

fail_pipe:
    mov $1, %rax
    mov $1, %rdi
    lea bad_pipe(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $18, %rdi
    syscall

groups_child:
    mov $39, %rax
    syscall
    mov %rax, %rbx
    mov $113, %rax
    syscall
    cmp %rbx, %rax
    jl fail_groups
    mov $147, %rax
    xor %rdi, %rdi
    syscall
    cmp %rbx, %rax
    jne fail_groups
    mov $132, %rax
    xor %rdi, %rdi
    syscall
    cmp %rbx, %rax
    jne fail_groups
    mov $1, %rax
    mov $1, %rdi
    lea pgid_ok(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $10, %rdi
    syscall

exec_start:
    mov $57, %rax
    syscall
    cmp $0, %rax
    je exec_child
exec_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_exec
    mov status(%rip), %rcx
    cmp $0x900, %rcx
    jne fail_exec
    mov $1, %rax
    mov $1, %rdi
    lea wait_exec_ok(%rip), %rsi
    mov $14, %rdx
    syscall

    mov $57, %rax
    syscall
    cmp $0, %rax
    je threads_child
threads_parent:
    mov $1, %rax
    mov $1, %rdi
    lea threads_ok(%rip), %rsi
    mov $12, %rdx
    syscall

threads_join_wait:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_threads_wait
    mov status(%rip), %rcx
    cmp $0x600, %rcx
    jne fail_threads_wait
    mov $1, %rax
    mov $1, %rdi
    lea threads_join_ok(%rip), %rsi
    mov $17, %rdx
    syscall

    mov $57, %rax
    syscall
    cmp $0, %rax
    je tcp_child
tcp_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_tcp
    mov status(%rip), %rcx
    cmp $0, %rcx
    jne fail_tcp
    mov $57, %rax
    syscall
    cmp $0, %rax
    je unix_child
unix_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_unix
    mov status(%rip), %rcx
    cmp $0, %rcx
    jne fail_unix
    mov $57, %rax
    syscall
    cmp $0, %rax
    je fault_child
    jmp fault_parent
fail_tcp:
    mov $1, %rax
    mov $1, %rdi
    lea bad_tcp(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $46, %rdi
    syscall

fail_unix:
    mov $1, %rax
    mov $1, %rdi
    lea bad_unix(%rip), %rsi
    mov $10, %rdx
    syscall
    mov $60, %rax
    mov $47, %rdi
    syscall

tcp_child:
    lea tcppath(%rip), %rdi
    lea tcpargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $46, %rdi
    syscall

unix_child:
    lea unixpath(%rip), %rdi
    lea unixargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $47, %rdi
    syscall

fault_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_fault
    mov status(%rip), %rcx
    cmp $0, %rcx
    jne fail_fault
    mov $1, %rax
    mov $1, %rdi
    lea fault_ok(%rip), %rsi
    mov $12, %rdx
    syscall
    mov $57, %rax
    syscall
    cmp $0, %rax
    je dyn_child
dyn_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_dyn
    mov status(%rip), %rcx
    cmp $0, %rcx
    jne fail_dyn
    mov $57, %rax
    syscall
    cmp $0, %rax
    je fuzz_child
fuzz_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_fuzz
    mov status(%rip), %rcx
    cmp $0, %rcx
    jne fail_fuzz
    mov $57, %rax
    syscall
    cmp $0, %rax
    je stress_child
stress_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_stress
    mov status(%rip), %rcx
    cmp $0, %rcx
    jne fail_stress
    mov $57, %rax
    syscall
    cmp $0, %rax
    je glibc_child
glibc_parent:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_glibc
    jmp exec_final_exit
fail_glibc:
    mov $1, %rax
    mov $1, %rdi
    lea bad_glibc(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $51, %rdi
    syscall
glibc_child:
    lea glibcpath(%rip), %rdi
    lea glibcargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $51, %rdi
    syscall
fail_fuzz:
fail_fuzz:
    mov $1, %rax
    mov $1, %rdi
    lea bad_fuzz(%rip), %rsi
    mov $10, %rdx
    syscall
    mov $60, %rax
    mov $49, %rdi
    syscall
fail_stress:
    mov $1, %rax
    mov $1, %rdi
    lea bad_stress(%rip), %rsi
    mov $13, %rdx
    syscall
    mov $60, %rax
    mov $50, %rdi
    syscall
fail_dyn:
    mov $1, %rax
    mov $1, %rdi
    lea bad_dyn(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $48, %rdi
    syscall
dyn_child:
    lea dynpath(%rip), %rdi
    lea dynargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $48, %rdi
    syscall
fuzz_child:
    lea fuzzpath(%rip), %rdi
    lea fuzzargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $49, %rdi
    syscall
stress_child:
    lea stresspath(%rip), %rdi
    lea stressargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $50, %rdi
    syscall
fault_child:
    lea faultpath(%rip), %rdi
    lea faultargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $45, %rdi
    syscall

fail_fault:
    mov $1, %rax
    mov $1, %rdi
    lea bad_fault(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $45, %rdi
    syscall

threads_child:
    lea threadspath(%rip), %rdi
    lea threadsargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $40, %rdi
    syscall

fail_threads:
    mov $1, %rax
    mov $1, %rdi
    lea bad_threads(%rip), %rsi
    mov $12, %rdx
    syscall
    mov $60, %rax
    mov $40, %rdi
    syscall

fail_threads_wait:
    mov $1, %rax
    mov $1, %rdi
    lea bad_threads_wait(%rip), %rsi
    mov $17, %rdx
    syscall
    mov $57, %rax
    syscall
    cmp $0, %rax
    je unix_child
unix_parent2:
    mov $61, %rax
    mov $-1, %rdi
    lea status(%rip), %rsi
    syscall
    cmp $0, %rax
    jle fail_unix
    mov status(%rip), %rcx
    cmp $0, %rcx
    jne fail_unix
    mov $57, %rax
    syscall
    cmp $0, %rax
    je fault_child
    jmp fault_parent

exec_final_exit:
    mov $60, %rax
    xor %rdi, %rdi
    syscall

exec_child:
    lea execpath(%rip), %rdi
    lea execargv(%rip), %rsi
    xor %rdx, %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $13, %rdi
    syscall

    syscall
    mov $60, %rax
    mov $40, %rdi
    syscall
time_child:
    lea timepath(%rip), %rdi
    lea timeargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $39, %rdi
    syscall
fs_child:
    lea fspath(%rip), %rdi
    lea fsargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $33, %rdi
    syscall

fail_fs:
    mov $1, %rax
    mov $1, %rdi
    lea bad_fs(%rip), %rsi
    mov $7, %rdx
    syscall
    mov $60, %rax
    mov $34, %rdi
    syscall

fail_time:
    mov $1, %rax
    mov $1, %rdi
    lea bad_time(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $39, %rdi
    syscall
musl_child:
    lea muslpath(%rip), %rdi
    lea muslargv(%rip), %rsi
    lea muslenv(%rip), %rdx
    mov $59, %rax
    syscall
    mov $60, %rax
    mov $26, %rdi
    syscall

fail_musl:
    mov $1, %rax
    mov $1, %rdi
    lea bad_musl(%rip), %rsi
    mov $10, %rdx
    syscall
    mov $60, %rax
    mov $27, %rdi
    syscall

eg_child:
    mov $231, %rax
    mov $5, %rdi
    syscall

    jmp threads_done

threads_done:
fail_exec:
    mov $1, %rax
    mov $1, %rdi
    lea bad_exec(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $16, %rdi
    syscall

child_path:
    mov $1, %rax
    mov $1, %rdi
    lea fork_ok(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $7, %rdi
    syscall

fail_tty:
    mov $1, %rax
    mov $1, %rdi
    lea bad_tty(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $9, %rdi
    syscall

fail_fatwrite:
    mov $1, %rax
    mov $1, %rdi
    lea bad_fatwrite(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $11, %rdi
    syscall

fail_mmap:
    mov $1, %rax
    mov $1, %rdi
    lea bad_mmap(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $14, %rdi
    syscall

fail_ext:
    mov $1, %rax
    mov $1, %rdi
    lea bad_ext(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $12, %rdi
    syscall

fail_extwrite:
    mov $1, %rax
    mov $1, %rdi
    lea bad_extwrite(%rip), %rsi
    mov $13, %rdx
    syscall
    mov $60, %rax
    mov $15, %rdi
    syscall

fail_sock:
    mov $1, %rax
    mov $1, %rdi
    lea bad_sock(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $10, %rdi
    syscall

fail_wait:
    mov $1, %rax
    mov $1, %rdi
    lea bad_wait(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $8, %rdi
    syscall

fail_pid:
    mov $1, %rax
    mov $1, %rdi
    lea bad_pid(%rip), %rsi
    mov $7, %rdx
    syscall
    mov $60, %rax
    mov $1, %rdi
    syscall

fail_brk:
    mov $1, %rax
    mov $1, %rdi
    lea bad_brk(%rip), %rsi
    mov $7, %rdx
    syscall
    mov $60, %rax
    mov $2, %rdi
    syscall

fail_open:
    mov $1, %rax
    mov $1, %rdi
    lea bad_open(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $3, %rdi
    syscall

fail_read:
    mov $1, %rax
    mov $1, %rdi
    lea bad_read(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $4, %rdi
    syscall

fail_close:
    mov $1, %rax
    mov $1, %rdi
    lea bad_close(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $5, %rdi
    syscall

fail_disk:
    mov $1, %rax
    mov $1, %rdi
    lea bad_disk(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $6, %rdi
    syscall

fail_stat:
    mov $1, %rax
    mov $1, %rdi
    lea bad_stat(%rip), %rsi
    mov $10, %rdx
    syscall
    mov $60, %rax
    mov $29, %rdi
    syscall

fail_clock:
    mov $1, %rax
    mov $1, %rdi
    lea bad_clock(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $35, %rdi
    syscall

fail_sleep:
    mov $1, %rax
    mov $1, %rdi
    lea bad_sleep(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $36, %rdi
    syscall

fail_timerfd:
    mov $1, %rax
    mov $1, %rdi
    lea bad_timerfd(%rip), %rsi
    mov $13, %rdx
    syscall
    mov $60, %rax
    mov $37, %rdi
    syscall

fail_alarm:
    mov $1, %rax
    mov $1, %rdi
    lea bad_alarm(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $38, %rdi
    syscall

fail_dops:
    mov $1, %rax
    mov $1, %rdi
    lea bad_dops(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $32, %rdi
    syscall

fail_dents:
    mov $1, %rax
    mov $1, %rdi
    lea bad_dents(%rip), %rsi
    mov $14, %rdx
    syscall
    mov $60, %rax
    mov $31, %rdi
    syscall

fail_cwd:
    mov $1, %rax
    mov $1, %rdi
    lea bad_cwd(%rip), %rsi
    mov $9, %rdx
    syscall
    mov $60, %rax
    mov $30, %rdi
    syscall

fail_lseek:
    mov $1, %rax
    mov $1, %rdi
    lea bad_lseek(%rip), %rsi
    mov $11, %rdx
    syscall
    mov $60, %rax
    mov $28, %rdi
    syscall

fail_tls:
    mov $1, %rax
    mov $1, %rdi
    lea bad_tls(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $20, %rdi
    syscall

fail_sig:
    mov $1, %rax
    mov $1, %rdi
    lea bad_sig(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $21, %rdi
    syscall

fail_killsig:
    mov $1, %rax
    mov $1, %rdi
    lea bad_killsig(%rip), %rsi
    mov $12, %rdx
    syscall
    mov $60, %rax
    mov $22, %rdi
    syscall

fail_futex:
    mov $1, %rax
    mov $1, %rdi
    lea bad_futex(%rip), %rsi
    mov $10, %rdx
    syscall
    mov $60, %rax
    mov $23, %rdi
    syscall

fail_rand:
    mov $1, %rax
    mov $1, %rdi
    lea bad_rand(%rip), %rsi
    mov $10, %rdx
    syscall
    mov $60, %rax
    mov $24, %rdi
    syscall

fail_eg:
    mov $1, %rax
    mov $1, %rdi
    lea bad_eg(%rip), %rsi
    mov $8, %rdx
    syscall
    mov $60, %rax
    mov $25, %rdi
    syscall

sig_handler:
    mov $1, %rax
    mov $1, %rdi
    lea sig_ok(%rip), %rsi
    mov $10, %rdx
    syscall
    ret

sigalarm_handler:
    mov $1, %rax
    mov $1, %rdi
    lea alarm_ok(%rip), %rsi
    mov $10, %rdx
    syscall
    ret

sigalarmact:
    .quad sigalarm_handler
    .quad 0x04000000
    .quad sig_restorer
    .quad 0

sig_restorer:
    mov $15, %eax
    syscall

.data
msg:
    .ascii "hello from userspace\n"
.equ msglen, . - msg
pid_ok:
    .ascii "pid ok\n"
brk_ok:
    .ascii "brk ok\n"
close_ok:
    .ascii "close ok\n"
fork_ok:
    .ascii "fork ok\n"
wait_ok:
    .ascii "wait ok\n"
tty_read_ok:
    .ascii "tty read ok\n"
tty_write_ok:
    .ascii "tty write ok\n"
tty_close_ok:
    .ascii "tty close ok\n"
sock_send_ok:
    .ascii "sock send ok\n"
sock_recv_ok:
    .ascii "sock recv ok\n"
sock_recv_skip:
    .ascii "sock recv skip\n"
bad_sock:
    .ascii "bad sock\n"
devtty:
    .asciz "/dev/tty"
bad_wait:
    .ascii "bad wait\n"
bad_tty:
    .ascii "bad tty\n"
disk_ok:
    .ascii "disk ok\n"
bad_pid:
    .ascii "bad pid\n"
bad_brk:
    .ascii "bad brk\n"
bad_open:
    .ascii "bad open\n"
bad_read:
    .ascii "bad read\n"
bad_close:
    .ascii "bad close\n"
bad_disk:
    .ascii "bad disk\n"
hello:
    .asciz "/initfs/hello.txt"
diskpath:
    .asciz "/fat/DISK.TXT"
buf:
    .skip 128
status:
    .skip 8
bindaddr:
    .word 2
    .byte 0x30, 0x3E
    .byte 0, 0, 0, 0
    .skip 8
sendaddr:
    .word 2
    .byte 0x30, 0x3B
    .byte 10, 0, 2, 2
    .skip 8
addrbuf:
    .skip 16
addrlen:
    .skip 8
sockmsg:
    .ascii "user socket ping\n"
.equ sockmsglen, . - sockmsg
outpath:
    .asciz "/fat/OUT.TXT"
extpath:
    .asciz "/ext4/TEST.TXT"
ext_read_ok:
    .ascii "ext4 read ok\n"
mmap_ok:
    .ascii "mmap ok\n"
ext_write_ok:
    .ascii "ext4 write ok\n"
ext_payload_ok:
    .ascii "ext4 payload ok\n"
bad_extwrite:
    .ascii "bad extwrite\n"
ck1:
    .ascii "c1\n"
ck2:
    .ascii "c2\n"
ck3:
    .ascii "c3\n"
extnew:
    .asciz "/ext4/NEW.TXT"
extpayload:
    .ascii "written to ext4\n"
msgpath:
    .asciz "/initfs/message.txt"
sendoff:
    .skip 8
sendfile_ok:
    .ascii "sendfile ok\n"
bad_sendfile:
    .ascii "bad sendfile\n"
ck_v1:
    .ascii "v1\n"
ck_v2:
    .ascii "v2\n"
execpath:
    .asciz "/initfs/HELLO.BIN"
pipefds2:
    .skip 8
pipepayload:
    .ascii "pipe message"
pipe_ok:
    .ascii "pipe ok\n"
pipe_payload_ok:
    .ascii "pipe payload ok\n"
groups_ok:
    .ascii "groups ok\n"
pgid_ok:
    .ascii "pgid ok\n"
bad_groups:
    .ascii "bad groups\n"
bad_pipe:
    .ascii "bad pipe\n"
execarg1:
    .asciz "from-parent"
execargv:
    .quad execpath
    .quad execarg1
    .quad 0
wait_exec_ok:
    .ascii "wait exec ok\n"
bad_exec:
    .ascii "bad exec\n"
bad_mmap:
    .ascii "bad mmap\n"
bad_ext:
    .ascii "bad ext4\n"
fatpayload:
    .ascii "written by user\n"
fat_write_ok:
    .ascii "fat write ok\n"
bad_fatwrite:
    .ascii "bad fatwrite\n"
extdir:
    .asciz "/ext4"
dentsbuf:
    .skip 512
dentscheck:
    .ascii "TEST.TXT"
tspbuf:
    .skip 16
sleepreq:
    .quad 0
    .quad 150000000
tspec:
    .quad 0
    .quad 0
    .quad 0
    .quad 100000000
alarmspec:
    .quad 0
    .quad 0
    .quad 0
    .quad 100000000
zerospec:
    .quad 0
    .quad 0
    .quad 0
    .quad 0
tdbuf:
    .skip 16
clock_ok:
    .ascii "clock ok\n"
sleep_ok:
    .ascii "sleep ok\n"
timerfd_ok:
    .ascii "timerfd ok\n"
alarm_ok:
    .ascii "alarm ok\n"
bad_clock:
    .ascii "bad clock\n"
bad_sleep:
    .ascii "bad sleep\n"
bad_timerfd:
    .ascii "bad timerfd\n"
bad_alarm:
    .ascii "bad alarm\n"
asmdir:
    .asciz "/ext4/ASM.DIR"
asmfile:
    .asciz "/ext4/ASM.DIR/f.txt"
dopsdata:
    .ascii "dops data\n"
dops_ok:
    .ascii "dops ok\n"
bad_dops:
    .ascii "bad dops\n"
dents_ok:
    .ascii "getdents ok\n"
bad_dents:
    .ascii "bad getdents\n"
statpath:
    .asciz "/ext4/TEST.TXT"
statbuf:
    .skip 256
chdirpath:
    .asciz "/ext4"
cwdbuf:
    .skip 128
cwdcheck:
    .asciz "/ext4"
statname:
    .asciz "TEST.TXT"
stat_ok:
    .ascii "stat ok\n"
cwd_ok:
    .ascii "cwd ok\n"
bad_stat:
    .ascii "bad stat\n"
bad_cwd:
    .ascii "bad cwd\n"
lseekcheck:
    .ascii "from"
preadcheck:
    .ascii "ext4\n"
lseek_ok:
    .ascii "lseek ok\n"
pread_ok:
    .ascii "pread ok\n"
bad_lseek:
    .ascii "bad lseek\n"
tlsbuf:
    .skip 64
tls_ok:
    .ascii "tls ok\n"
bad_tls:
    .ascii "bad tls\n"
sigact:
    .quad sig_handler
    .quad 0x04000000
    .quad sig_restorer
    .quad 0
sig_ok:
    .ascii "signal ok\n"
sigback_ok:
    .ascii "sigback ok\n"
bad_sig:
    .ascii "bad sig\n"
killsig_ok:
    .ascii "killsig ok\n"
bad_killsig:
    .ascii "bad killsig\n"
futval:
    .long 1
    .long 0
futex_ok:
    .ascii "futex ok\n"
bad_futex:
    .ascii "bad futex\n"
random_ok:
    .ascii "random ok\n"
bad_rand:
    .ascii "bad random\n"
exitgroup_ok:
    .ascii "exitgroup ok\n"
bad_eg:
    .ascii "bad eg\n"
muslpath:
    .asciz "/ext4/MUSL.BIN"
muslarg1:
    .asciz "pie"
muslargv:
    .quad muslpath
    .quad muslarg1
    .quad 0
muslenv:
    .quad 0
musl_ok:
    .ascii "musl ok\n"
bad_musl:
    .ascii "bad musl\n"
threadsargv:
    .quad threadspath
    .quad 0
threads_join_ok:
    .ascii "threads joined ok\n"
bad_threads_wait:
    .ascii "bad threads wait\n"
faultargv:
    .quad faultpath
    .quad 0
faultpath:
    .asciz "/ext4/FAULT.BIN"
tcpargv:
    .quad tcppath
    .quad 0
tcppath:
    .asciz "/ext4/TCP.BIN"
bad_tcp:
    .ascii "bad tcp\n"
unixargv:
    .quad unixpath
    .quad 0
unixpath:
    .asciz "/ext4/UNIX.BIN"
dynpath:
    .asciz "/ext4/bin/busybox"
fuzzpath:
    .asciz "/ext4/FZ.BIN"
stresspath:
    .asciz "/ext4/STRESS.BIN"
glibcpath:
    .asciz "/ext4/bin/hello"
glibcargv:
    .quad glibcpath
    .quad 0
bad_glibc:
    .ascii "bad glibc\n"

fuzzargv:
    .quad fuzzpath
    .quad 0
stressargv:
    .quad stresspath
    .quad 0
bad_fuzz:
    .ascii "bad fuzz\n"
bad_stress:
    .ascii "bad stress\n"
dynargv:
    .quad dynarg0
    .quad dynarg1
    .quad dynarg2
    .quad 0
dynarg0:
    .asciz "busybox"
dynarg1:
    .asciz "echo"
dynarg2:
    .asciz "dyn ok"
bad_unix:
    .ascii "bad unix\n"
fault_ok:
    .ascii "fault ok\n"
bad_fault:
    .ascii "bad fault\n"
bad_dyn:
    .ascii "bad dyn\n"
threads_ok:
    .ascii "threads ok\n"
threadspath:
    .asciz "/ext4/THREADS.BIN"
bad_threads:
    .ascii "bad threads\n"
timepath:
    .asciz "/ext4/TIME.BIN"
timeargv:
    .quad timepath
    .quad 0
bad_time:
    .ascii "bad time\n"
fspath:
    .asciz "/ext4/FS.BIN"
fsarg1:
    .asciz "fs"
fsargv:
    .quad fspath
    .quad fsarg1
    .quad 0
fs_ok:
    .ascii "fs ok\n"
bad_fs:
    .ascii "bad fs\n"
