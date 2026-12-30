// x15 = frame size / 16. Touches each page down to it; may use x16 and x17 only.
    .globl __chkstk
    .text
    .p2align 2
__chkstk:
    lsl x16, x15, #4
    mov x17, sp
1:  sub x17, x17, #0x1000
    subs x16, x16, #0x1000
    ldr xzr, [x17]
    b.gt 1b
    ret
    .globl _setjmpex
    .p2align 2
_setjmpex:
    adrp x16, __imp___intrinsic_setjmpex
    ldr x16, [x16, :lo12:__imp___intrinsic_setjmpex]
    br x16
