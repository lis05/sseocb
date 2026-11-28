#pragma once

#include "stddef.h"

typedef long time_t;

static inline time_t time(time_t *t) {
    if (t) {
        *t = 0;
    }
    return 0;
}
