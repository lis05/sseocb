#include "memory.h"

void *memset(void *ptr, int value, size_t num) {
    char *byte_ptr = (char*)ptr;
    while (num--) {
        *(byte_ptr++) = value;
    }

    return ptr;
}

void *memcpy(void *dest, const void *src, size_t n) {
    for (size_t i = 0; i < n; i++) {
        *((char*)(dest) + i) = *((const char*)(src) + i);
    }
    return dest;
}

void *memmove(void *dest, const void *src, size_t n) {
    char *d = (char *)dest;
    const char *s = (const char *)src;
    if (d < s) {
        while (n--) {
            *d++ = *s++;
        }
    } else {
        d += n;
        s += n;
        while (n--) {
            *--d = *--s;
        }
    }
    return dest;
}

int memcmp(const void *ptr1, const void *ptr2, size_t n) {
    const char *byte1 = (const char*)ptr1;
    const char *byte2 = (const char*)ptr2;

    for (size_t i = 0; i < n; i++) {
        if (byte1[i] < byte2[i]) {
            return -1;
        }
        else if (byte1[i] > byte2[i]) {
            return 1;
        }
    }

    return 0;
}

void *memchr(const void *ptr, int ch, size_t count) {
    const unsigned char *p = (const unsigned char *)ptr;
    unsigned char c = (unsigned char)ch;
    for (size_t i = 0; i < count; i++) {
        if (p[i] == c) return (void *)(p + i);
    }
    return NULL;
}
