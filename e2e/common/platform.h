#pragma once

#include <stddef.h>
#include <stdint.h>

#ifndef __weak
#define __weak __attribute__((weak))
#endif

uint8_t serial_read_byte(void);
void serial_write_byte(uint8_t byte);
void disable_watchdogs(void);
