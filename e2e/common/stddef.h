#pragma once

#define NULL ((void*)0)
#ifndef offsetof
#define offsetof(type, member) __builtin_offsetof(type, member)
#endif

typedef unsigned int size_t;
typedef unsigned int uintptr_t;
typedef int intptr_t;
typedef unsigned int uint32_t;
typedef int int32_t;
typedef unsigned short uint16_t;
typedef short int16_t;
typedef unsigned char uint8_t;
typedef signed char int8_t;
typedef long long int64_t;
typedef unsigned long long uint64_t;
typedef int ptrdiff_t;

#ifndef __cplusplus
typedef _Bool bool;
#define true 1
#define false 0
#endif
