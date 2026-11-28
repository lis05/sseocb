#pragma once

#include "platform.h"

void uart_putc(char c);

void uart_puts(const char *s);
void uart_print_uint(unsigned int n);
void uart_print_int(int n);
