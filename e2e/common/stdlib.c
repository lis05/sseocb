#include "stdlib.h"
#include "ctype.h"
#include "misc.h"
#include "memory.h"

#define HEAP_CHUNKS (HEAP_SIZE / HEAP_CHUNK_SIZE)

struct __attribute__((aligned(HEAP_CHUNK_SIZE))) heap_chunk {
    char data[HEAP_CHUNK_SIZE];
};

static struct heap_chunk heap[HEAP_CHUNKS];
static uint16_t heap_count[HEAP_CHUNKS];

void *malloc(size_t size) {
    if (size == 0 || size > HEAP_SIZE) {
        return NULL;
    }

    int chunks_needed = (int)((size + HEAP_CHUNK_SIZE - 1) / HEAP_CHUNK_SIZE);
    if (chunks_needed > HEAP_CHUNKS) {
        return NULL;
    }

    int consecutive_free = 0;
    int start_index = 0;

    for (int i = 0; i < HEAP_CHUNKS; i++) {
        if (heap_count[i] > 0) {
            // Skip the allocated block
            i += heap_count[i] - 1; // -1 because loop does i++
            consecutive_free = 0;
            start_index = i + 1;
        } else {
            consecutive_free++;
            if (consecutive_free == chunks_needed) {
                heap_count[start_index] = (uint16_t)chunks_needed;
                return (void *)&heap[start_index];
            }
        }
    }

    return NULL;
}

void free(void *ptr) {
    if (ptr == NULL) {
        return;
    }

    char *p = (char *)ptr;
    char *h_start = (char *)heap;
    char *h_end = (char *)(heap + HEAP_CHUNKS);

    // Range check
    if (p < h_start || p >= h_end) {
        exit(ERR_HEAP);
    }

    size_t offset = (size_t)(p - h_start);
    if (offset % HEAP_CHUNK_SIZE != 0) {
        exit(ERR_HEAP);
    }

    size_t index = offset / HEAP_CHUNK_SIZE;
    if (index >= HEAP_CHUNKS) {
        exit(ERR_HEAP);
    }

    heap_count[index] = 0;
}

void *realloc(void *ptr, size_t size) {
    if (ptr == NULL) {
        return malloc(size);
    }

    if (size == 0) {
        free(ptr);
        return NULL;
    }

    char *p = (char *)ptr;
    char *h_start = (char *)heap;
    char *h_end = (char *)(heap + HEAP_CHUNKS);

    if (p < h_start || p >= h_end) {
        exit(ERR_HEAP);
    }

    size_t offset = (size_t)(p - h_start);
    if (offset % HEAP_CHUNK_SIZE != 0) {
        exit(ERR_HEAP);
    }

    size_t index = offset / HEAP_CHUNK_SIZE;
    if (index >= HEAP_CHUNKS) {
        exit(ERR_HEAP);
    }

    size_t old_chunks = heap_count[index];
    size_t old_size = old_chunks * HEAP_CHUNK_SIZE;

    void *new_ptr = malloc(size);
    if (new_ptr == NULL) {
        return NULL;
    }

    size_t copy_size = (size < old_size) ? size : old_size;
    memcpy(new_ptr, ptr, copy_size);
    free(ptr);
    return new_ptr;
}

int abs(int x) {
    return (x < 0) ? -x : x;
}

int64_t labs(int64_t x) {
    return (x < 0) ? -x : x;
}

long atol(const char *s) {
    return strtol(s, NULL, 10);
}


static unsigned long _rand_seed = 1;

void srand(unsigned int seed) {
    _rand_seed = seed;
}

int rand(void) {
    _rand_seed = _rand_seed * 1103515245UL + 12345UL;
    return (int)((_rand_seed / 65536UL) % 32768UL);
}

// https://git.musl-libc.org/cgit/musl/tree/src/stdlib/atoi.c
int atoi(const char *s)
{
	int n=0, neg=0;
	while (isspace(*s)) s++;
	switch (*s) {
	case '-': neg=1;
	case '+': s++;
	}
	/* Compute n as a negative number to avoid overflow on INT_MIN */
	while (isdigit(*s))
		n = 10*n - (*s++ - '0');
	return neg ? n : -n;
}

void abort(void) {
    exit(1);
}

void *bsearch(const void *key, const void *base, size_t nmemb, size_t size,
              int (*compar)(const void *, const void *)) {
    size_t l = 0;
    size_t r = nmemb;
    while (l < r) {
        size_t m = l + (r - l) / 2;
        const void *p = (const char *)base + m * size;
        int cmp = compar(key, p);
        if (cmp < 0) {
            r = m;
        } else if (cmp > 0) {
            l = m + 1;
        } else {
            return (void *)p;
        }
    }
    return NULL;
}
