#include "setjmp.h"

__attribute__((naked)) int setjmp(jmp_buf env) {
    __asm__ volatile (
        "sw ra, 0(a0)\n"
        "sw sp, 4(a0)\n"
        "sw s0, 8(a0)\n"
        "sw s1, 12(a0)\n"
        "li a0, 0\n"
        "ret\n"
    );
}

__attribute__((naked)) void longjmp(jmp_buf env, int val) {
    __asm__ volatile (
        "lw ra, 0(a0)\n"
        "lw sp, 4(a0)\n"
        "lw s0, 8(a0)\n"
        "lw s1, 12(a0)\n"
        "mv a0, a1\n"
        "bnez a0, 1f\n"
        "li a0, 1\n"
        "1: ret\n"
    );
}
