#pragma once

void __assert(int value);

#define assert(x) do { __assert((int)(x)); } while (0)
