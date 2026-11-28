#pragma once

#include "stddef.h"

#ifndef HEAP_SIZE
#define HEAP_SIZE 4096
#endif

#ifndef HEAP_CHUNK_SIZE
#define HEAP_CHUNK_SIZE 16
#endif

#ifndef RAND_MAX
#define RAND_MAX 32767
#endif

void *malloc(size_t size);
void *realloc(void *ptr, size_t size);
void free(void *ptr);
void abort(void);
void exit(int status);

void *bsearch(const void *key, const void *base, size_t nmemb, size_t size,
              int (*compar)(const void *, const void *));

int abs(int x);
int64_t labs(int64_t x);
void srand(unsigned int seed);
int rand(void);

long strtol(const char *nptr, char **endptr, register int base);
long long strtoll(const char *nptr, char **endptr, int base);
unsigned long strtoul(const char *nptr, char **endptr, register int base);
unsigned long long strtoull(const char *nptr, char **endptr, int base);
double strtod(const char *nptr, char **endptr);
double atof(const char *nptr);
int atoi(const char *s);
long atol(const char *s);

