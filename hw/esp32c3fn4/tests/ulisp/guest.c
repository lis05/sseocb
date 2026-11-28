#include <common.h>

void initworkspace(void);
void initenv(void);
int ulisp_eval_line(const char *str);

static int get_paren_depth(const char *s, int len) {
    int depth = 0;
    int in_str = 0;
    for (int i = 0; i < len; i++) {
        char ch = s[i];
        if (ch == '"' && (i == 0 || s[i - 1] != '\\')) {
            in_str = !in_str;
        } else if (!in_str) {
            if (ch == ';') {
                while (i < len && s[i] != '\n') i++;
            } else if (ch == '(') {
                depth++;
            } else if (ch == ')') {
                depth--;
            }
        }
    }
    return depth;
}

static int is_all_whitespace(const char *s, int len) {
    for (int i = 0; i < len; i++) {
        if (!isspace(s[i])) {
            return 0;
        }
    }
    return 1;
}

void _start(void) {
    disable_watchdogs();
    initworkspace();
    initenv();

    uart_puts("\r\n=== Bare-Metal ESP32-C3 uLisp ===\r\n");
    uart_puts("Type a Lisp expression and press Enter.\r\n\r\n");
    uart_puts(">>> ");

    char line_buf[512];
    int len = 0;
    int last_was_cr = 0;

    while (1) {
        uint8_t b = serial_read_byte();
        char c = (char)b;

        // Enter: CR ('\r') or LF ('\n')
        if (c == '\r' || c == '\n') {
            if (c == '\n' && last_was_cr) {
                last_was_cr = 0;
                continue;
            }
            last_was_cr = (c == '\r');

            // If empty line entered during multi-line mode, abort multi-line
            if (len > 0 && line_buf[len - 1] == '\n') {
                uart_puts("\r\n>>> ");
                len = 0;
                continue;
            }

            int depth = get_paren_depth(line_buf, len);
            if (depth > 0 && len < (int)sizeof(line_buf) - 2) {
                // Continuation line
                line_buf[len++] = '\n';
                uart_puts("\r\n... ");
            } else {
                uart_puts("\r\n");
                line_buf[len] = '\0';
                if (len > 0 && !is_all_whitespace(line_buf, len)) {
                    ulisp_eval_line(line_buf);
                }
                len = 0;
                uart_puts(">>> ");
            }
        } else {
            last_was_cr = 0;

            if (c == '\b' || (uint8_t)c == 0x7F) {
                // Backspace (only within current line)
                if (len > 0 && line_buf[len - 1] != '\n') {
                    len--;
                    uart_puts("\b \b");
                }
            } else if (c == 0x03) {
                // Ctrl-C: cancel line
                uart_puts("^C\r\n>>> ");
                len = 0;
            } else if (c == 0x15) {
                // Ctrl-U: erase current line
                while (len > 0 && line_buf[len - 1] != '\n') {
                    uart_puts("\b \b");
                    len--;
                }
            } else if (c >= 32 && c <= 126) {
                // Printable character
                if (len < (int)sizeof(line_buf) - 1) {
                    line_buf[len++] = c;
                    uart_putc(c);
                }
            } else if (c == '\t') {
                // Tab -> 2 spaces
                if (len < (int)sizeof(line_buf) - 2) {
                    line_buf[len++] = ' ';
                    line_buf[len++] = ' ';
                    uart_puts("  ");
                }
            }
        }
    }
}
