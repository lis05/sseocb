#include <common.h>

void initworkspace(void);
void initenv(void);
void ulisp_eval_string(const char *str);

void _start(void) {
    uart_puts("step1\n");
    initworkspace();
    uart_puts("step2\n");
    initenv();
    uart_puts("step3\n");
    ulisp_eval_string("(dotimes (i 10) (princ (+ i 1)) (princ \" \"))\n");
    exit(0);
}
