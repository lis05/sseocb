#include <common.h>

void disable_watchdogs(void);
void startrek_main(void);

void _start(void) {
    disable_watchdogs();
    uart_puts("\r\n\r\n=== Super Star Trek (ESP32-C3 Bare-Metal) ===\r\n\r\n");
    startrek_main();
    uart_puts("\r\nSession terminated. System halted.\r\n");
    while (1) {
    }
}
