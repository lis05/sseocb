#include <common.h>
#include "tinyscheme/include/scheme-private.h"
#include "tinyscheme/include/scheme.h"


static scheme sc;

void _start(void) {
    uart_puts("step1\n");
    if (!scheme_init(&sc)) {
        uart_puts("scheme_init failed\n");
        exit(1);
    }
    uart_puts("step2\n");
    scheme_set_output_port_file(&sc, stdout);
    uart_puts("step3\n");
    scheme_load_string(&sc, "(let loop ((i 1)) (if (<= i 10) (begin (display i) (display \" \") (loop (+ i 1))))) (newline)");
    scheme_deinit(&sc);
    exit(0);
}
