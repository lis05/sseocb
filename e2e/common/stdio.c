#include "stdio.h"
#include "uart.h"
#include "ctype.h"
#include "stdlib.h"


FILE *stdin = (FILE *)0;
FILE *stdout = (FILE *)1;
FILE *stderr = (FILE *)2;

int putchar(int c) {
    uart_putc((char)c);
    return (unsigned char)c;
}

int puts(const char *s) {
    if (!s) s = "(null)";
    while (*s) {
        uart_putc(*s++);
    }
    uart_putc('\n');
    return 0;
}

char *fgets(char *s, int size, FILE *stream) {
    (void)stream;
    if (s && size > 0) {
        s[0] = '\0';
    }
    return (char *)0;
}

typedef struct {
    char *buf;
    size_t size;
    size_t count;
    void (*putc)(char c, void *ctx);
} out_stream_t;

static void stream_putc(out_stream_t *stream, char c) {
    if (stream->putc) {
        stream->putc(c, stream);
    } else if (stream->buf && stream->size > 0) {
        if (stream->count < stream->size - 1) {
            stream->buf[stream->count] = c;
        }
    }
    stream->count++;
}

static void uart_callback(char c, void *ctx) {
    (void)ctx;
    uart_putc(c);
}

static void format_core(out_stream_t *out, const char *fmt, va_list ap) {
    while (*fmt) {
        if (*fmt != '%') {
            stream_putc(out, *fmt++);
            continue;
        }

        fmt++; // Skip '%'
        if (*fmt == '\0') break;
        if (*fmt == '%') {
            stream_putc(out, '%');
            fmt++;
            continue;
        }

        // Flags
        int flag_left = 0;
        int flag_zero = 0;
        int flag_plus = 0;
        int flag_space = 0;
        int flag_hash = 0;

        while (1) {
            if (*fmt == '-') flag_left = 1;
            else if (*fmt == '0') flag_zero = 1;
            else if (*fmt == '+') flag_plus = 1;
            else if (*fmt == ' ') flag_space = 1;
            else if (*fmt == '#') flag_hash = 1;
            else break;
            fmt++;
        }
        if (flag_left) flag_zero = 0;

        // Width
        int width = 0;
        if (*fmt == '*') {
            width = va_arg(ap, int);
            if (width < 0) {
                flag_left = 1;
                flag_zero = 0;
                width = -width;
            }
            fmt++;
        } else {
            while (*fmt >= '0' && *fmt <= '9') {
                width = width * 10 + (*fmt - '0');
                fmt++;
            }
        }

        // Precision
        int prec = -1;
        if (*fmt == '.') {
            fmt++;
            prec = 0;
            if (*fmt == '*') {
                prec = va_arg(ap, int);
                fmt++;
            } else {
                while (*fmt >= '0' && *fmt <= '9') {
                    prec = prec * 10 + (*fmt - '0');
                    fmt++;
                }
            }
        }

        // Length modifiers
        int is_long = 0;
        int is_long_long = 0;
        if (*fmt == 'l') {
            fmt++;
            if (*fmt == 'l') {
                is_long_long = 1;
                fmt++;
            } else {
                is_long = 1;
            }
        } else if (*fmt == 'z') {
            is_long = 1;
            fmt++;
        } else if (*fmt == 'h') {
            fmt++;
            if (*fmt == 'h') fmt++;
        }

        char spec = *fmt;
        if (spec == '\0') break;
        fmt++;

        if (spec == 'c') {
            char c = (char)va_arg(ap, int);
            if (!flag_left) {
                for (int i = 0; i < width - 1; i++) stream_putc(out, ' ');
            }
            stream_putc(out, c);
            if (flag_left) {
                for (int i = 0; i < width - 1; i++) stream_putc(out, ' ');
            }
        } else if (spec == 's') {
            const char *s = va_arg(ap, const char *);
            if (!s) s = "(null)";
            int len = 0;
            while (s[len] && (prec < 0 || len < prec)) len++;
            if (!flag_left) {
                for (int i = 0; i < width - len; i++) stream_putc(out, ' ');
            }
            for (int i = 0; i < len; i++) {
                stream_putc(out, s[i]);
            }
            if (flag_left) {
                for (int i = 0; i < width - len; i++) stream_putc(out, ' ');
            }
        } else if (spec == 'd' || spec == 'i') {
            long long val;
            if (is_long_long) val = va_arg(ap, long long);
            else if (is_long) val = va_arg(ap, long);
            else val = va_arg(ap, int);

            unsigned long long uval;
            char sign_char = 0;
            if (val < 0) {
                sign_char = '-';
                uval = (unsigned long long)(-(val + 1)) + 1ULL;
            } else if (flag_plus) {
                sign_char = '+';
                uval = (unsigned long long)val;
            } else if (flag_space) {
                sign_char = ' ';
                uval = (unsigned long long)val;
            } else {
                uval = (unsigned long long)val;
            }

            char digits[32];
            int num_len = 0;
            if (uval == 0 && prec != 0) {
                digits[num_len++] = '0';
            } else {
                while (uval > 0) {
                    digits[num_len++] = (char)('0' + (uval % 10));
                    uval /= 10;
                }
            }

            int zeroes = (prec > num_len) ? (prec - num_len) : 0;
            int total_len = num_len + zeroes + (sign_char ? 1 : 0);
            if (flag_zero && prec < 0 && width > total_len) {
                zeroes += width - total_len;
                total_len = width;
            }

            if (!flag_left) {
                for (int i = 0; i < width - total_len; i++) stream_putc(out, ' ');
            }
            if (sign_char) stream_putc(out, sign_char);
            for (int i = 0; i < zeroes; i++) stream_putc(out, '0');
            for (int i = num_len - 1; i >= 0; i--) stream_putc(out, digits[i]);
            if (flag_left) {
                for (int i = 0; i < width - total_len; i++) stream_putc(out, ' ');
            }
        } else if (spec == 'u' || spec == 'x' || spec == 'X' || spec == 'o' || spec == 'p') {
            unsigned long long uval;
            int base = 10;
            const char *hex_digits = (spec == 'X') ? "0123456789ABCDEF" : "0123456789abcdef";

            if (spec == 'p') {
                uval = (unsigned long)(size_t)va_arg(ap, void *);
                base = 16;
            } else if (spec == 'x' || spec == 'X') {
                base = 16;
                if (is_long_long) uval = va_arg(ap, unsigned long long);
                else if (is_long) uval = va_arg(ap, unsigned long);
                else uval = va_arg(ap, unsigned int);
            } else if (spec == 'o') {
                base = 8;
                if (is_long_long) uval = va_arg(ap, unsigned long long);
                else if (is_long) uval = va_arg(ap, unsigned long);
                else uval = va_arg(ap, unsigned int);
            } else {
                base = 10;
                if (is_long_long) uval = va_arg(ap, unsigned long long);
                else if (is_long) uval = va_arg(ap, unsigned long);
                else uval = va_arg(ap, unsigned int);
            }

            char digits[32];
            int num_len = 0;
            if (uval == 0 && prec != 0) {
                digits[num_len++] = '0';
            } else {
                while (uval > 0) {
                    digits[num_len++] = hex_digits[uval % base];
                    uval /= base;
                }
            }

            int zeroes = (prec > num_len) ? (prec - num_len) : 0;
            int total_len = num_len + zeroes;
            if (flag_zero && prec < 0 && width > total_len) {
                zeroes += width - total_len;
                total_len = width;
            }

            if (!flag_left) {
                for (int i = 0; i < width - total_len; i++) stream_putc(out, ' ');
            }
            for (int i = 0; i < zeroes; i++) stream_putc(out, '0');
            for (int i = num_len - 1; i >= 0; i--) stream_putc(out, digits[i]);
            if (flag_left) {
                for (int i = 0; i < width - total_len; i++) stream_putc(out, ' ');
            }
        } else if (spec == 'f' || spec == 'F' || spec == 'g' || spec == 'G') {
            double val = va_arg(ap, double);
            int is_g = (spec == 'g' || spec == 'G');
            if (prec < 0) prec = 6;
            if (prec > 9) prec = 9;

            char sign_char = 0;
            if (val < 0.0) {
                sign_char = '-';
                val = -val;
            } else if (flag_plus) {
                sign_char = '+';
            } else if (flag_space) {
                sign_char = ' ';
            }

            // Rounding
            double rounder = 0.5;
            for (int i = 0; i < prec; i++) rounder /= 10.0;
            val += rounder;

            unsigned long int_part = (unsigned long)val;
            double frac = val - (double)int_part;

            char int_buf[32];
            int int_len = 0;
            if (int_part == 0) {
                int_buf[int_len++] = '0';
            } else {
                while (int_part > 0) {
                    int_buf[int_len++] = (char)('0' + (int_part % 10));
                    int_part /= 10;
                }
            }

            char frac_buf[16];
            int frac_len = 0;
            for (int i = 0; i < prec; i++) {
                frac *= 10.0;
                int digit = (int)frac;
                if (digit > 9) digit = 9;
                if (digit < 0) digit = 0;
                frac_buf[frac_len++] = (char)('0' + digit);
                frac -= (double)digit;
            }

            if (is_g && frac_len > 0) {
                while (frac_len > 0 && frac_buf[frac_len - 1] == '0') {
                    frac_len--;
                }
            }

            int num_len = int_len + (frac_len > 0 ? (1 + frac_len) : 0);
            int total_len = num_len + (sign_char ? 1 : 0);

            if (!flag_left) {
                for (int i = 0; i < width - total_len; i++) stream_putc(out, ' ');
            }
            if (sign_char) stream_putc(out, sign_char);
            for (int i = int_len - 1; i >= 0; i--) stream_putc(out, int_buf[i]);
            if (frac_len > 0) {
                stream_putc(out, '.');
                for (int i = 0; i < frac_len; i++) stream_putc(out, frac_buf[i]);
            }
            if (flag_left) {
                for (int i = 0; i < width - total_len; i++) stream_putc(out, ' ');
            }
        }
    }
}

int vprintf(const char *format, va_list ap) {
    out_stream_t stream = {
        .buf = (char *)0,
        .size = 0,
        .count = 0,
        .putc = uart_callback,
    };
    format_core(&stream, format, ap);
    return (int)stream.count;
}

int printf(const char *format, ...) {
    va_list ap;
    va_start(ap, format);
    int ret = vprintf(format, ap);
    va_end(ap);
    return ret;
}

int fprintf(FILE *stream, const char *format, ...) {
    (void)stream;
    va_list ap;
    va_start(ap, format);
    int ret = vprintf(format, ap);
    va_end(ap);
    return ret;
}

int vsnprintf(char *str, size_t size, const char *format, va_list ap) {
    out_stream_t stream = {
        .buf = str,
        .size = size,
        .count = 0,
        .putc = (void *)0,
    };
    format_core(&stream, format, ap);
    if (str && size > 0) {
        size_t null_idx = (stream.count < size) ? stream.count : (size - 1);
        str[null_idx] = '\0';
    }
    return (int)stream.count;
}

int snprintf(char *str, size_t size, const char *format, ...) {
    va_list ap;
    va_start(ap, format);
    int ret = vsnprintf(str, size, format, ap);
    va_end(ap);
    return ret;
}

int vsprintf(char *str, const char *format, va_list ap) {
    return vsnprintf(str, (size_t)-1, format, ap);
}

int sprintf(char *str, const char *format, ...) {
    va_list ap;
    va_start(ap, format);
    int ret = vsprintf(str, format, ap);
    va_end(ap);
    return ret;
}

FILE *fopen(const char *filename, const char *mode) {
    (void)filename;
    (void)mode;
    return (FILE *)0;
}

FILE *freopen(const char *filename, const char *mode, FILE *stream) {
    (void)filename;
    (void)mode;
    (void)stream;
    return (FILE *)0;
}

int fclose(FILE *stream) {
    (void)stream;
    return 0;
}

int fseek(FILE *stream, long offset, int whence) {
    (void)stream;
    (void)offset;
    (void)whence;
    return 0;
}

long ftell(FILE *stream) {
    (void)stream;
    return 0;
}

void rewind(FILE *stream) {
    (void)stream;
}

int fgetc(FILE *stream) {
    (void)stream;
    return EOF;
}

int ungetc(int c, FILE *stream) {
    (void)stream;
    return c;
}


int fputc(int c, FILE *stream) {
    (void)stream;
    uart_putc((char)c);
    return (unsigned char)c;
}

int fputs(const char *s, FILE *stream) {
    (void)stream;
    if (!s) return 0;
    while (*s) {
        uart_putc(*s++);
    }
    return 0;
}

size_t fwrite(const void *ptr, size_t size, size_t nmemb, FILE *stream) {
    (void)stream;
    const char *p = (const char *)ptr;
    size_t total = size * nmemb;
    for (size_t i = 0; i < total; i++) {
        uart_putc(p[i]);
    }
    return nmemb;
}

size_t fread(void *ptr, size_t size, size_t nmemb, FILE *stream) {
    (void)ptr;
    (void)size;
    (void)nmemb;
    (void)stream;
    return 0;
}

int feof(FILE *stream) {
    (void)stream;
    return 1;
}

int ferror(FILE *stream) {
    (void)stream;
    return 0;
}

int fflush(FILE *stream) {
    (void)stream;
    return 0;
}

int vsscanf(const char *str, const char *format, va_list ap) {
    int count = 0;
    while (*format) {
        if (isspace(*format)) {
            while (isspace(*str)) str++;
            format++;
            continue;
        }
        if (*format != '%') {
            if (*str != *format) return count;
            str++;
            format++;
            continue;
        }
        format++;
        if (*format == '%') {
            if (*str != '%') return count;
            str++;
            format++;
            continue;
        }

        int is_long = 0;
        if (*format == 'l') {
            is_long = 1;
            format++;
            if (*format == 'l') {
                is_long = 2;
                format++;
            }
        }

        char conv = *format++;
        if (conv != 'c') {
            while (isspace(*str)) str++;
        }

        if (!*str && conv != 'c') {
            return count ? count : EOF;
        }

        if (conv == 'd' || conv == 'i') {
            char *end;
            long val = strtol(str, &end, conv == 'i' ? 0 : 10);
            if (end == str) return count;
            str = end;
            if (is_long >= 1) {
                *va_arg(ap, long *) = val;
            } else {
                *va_arg(ap, int *) = (int)val;
            }
            count++;
        } else if (conv == 'u' || conv == 'x' || conv == 'X' || conv == 'o') {
            char *end;
            int base = 10;
            if (conv == 'x' || conv == 'X') base = 16;
            else if (conv == 'o') base = 8;
            unsigned long val = strtoul(str, &end, base);
            if (end == str) return count;
            str = end;
            if (is_long >= 1) {
                *va_arg(ap, unsigned long *) = val;
            } else {
                *va_arg(ap, unsigned int *) = (unsigned int)val;
            }
            count++;
        } else if (conv == 's') {
            char *out = va_arg(ap, char *);
            if (!*str) return count;
            while (*str && !isspace(*str)) {
                *out++ = *str++;
            }
            *out = '\0';
            count++;
        } else if (conv == 'c') {
            char *out = va_arg(ap, char *);
            if (!*str) return count;
            *out = *str++;
            count++;
        } else {
            return count;
        }
    }
    return count;
}

int sscanf(const char *str, const char *format, ...) {
    va_list ap;
    va_start(ap, format);
    int res = vsscanf(str, format, ap);
    va_end(ap);
    return res;
}

