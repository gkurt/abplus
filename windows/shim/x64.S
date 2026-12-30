// rax = frame size. Touches each page down to it, and changes no register: the caller subtracts from rsp.
    .globl __chkstk
    .text
    .p2align 4
__chkstk:
    pushq %rcx
    pushq %rax
    cmpq $0x1000, %rax
    leaq 24(%rsp), %rcx
    jb 2f
1:  subq $0x1000, %rcx
    testb %cl, (%rcx)
    subq $0x1000, %rax
    cmpq $0x1000, %rax
    ja 1b
2:  subq %rax, %rcx
    testb %cl, (%rcx)
    popq %rax
    popq %rcx
    retq
// A jump, so that setjmp sees its caller's return address and stack.
    .globl _setjmp
    .p2align 4
_setjmp:
    jmpq *__imp___intrinsic_setjmp(%rip)
// Both are called in the middle of a function, and may change no register but rcx.
    .globl __security_check_cookie
    .p2align 4
__security_check_cookie:
    cmpq __security_cookie(%rip), %rcx
    jne 1f
    retq
1:  movl $2, %ecx
    int $0x29
    .globl guard_call
    .p2align 4
guard_call:
    jmpq *%rax
