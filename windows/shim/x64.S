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
