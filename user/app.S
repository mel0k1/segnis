.global _start
.text
_start:
    mov $1, %rax
    mov $1, %rdi
    lea exec_msg(%rip), %rsi
    mov $8, %rdx
    syscall
    mov 16(%rsp), %rsi
    xor %rdx, %rdx
strlen:
    cmpb $0, (%rsi,%rdx)
    je strlen_done
    inc %rdx
    jmp strlen
strlen_done:
    cmp $0, %rdx
    je no_arg
    mov $1, %rax
    mov $1, %rdi
    syscall
no_arg:
    mov $60, %rax
    mov $9, %rdi
    syscall
.data
exec_msg:
    .ascii "exec ok\n"
