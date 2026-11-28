#include "assert.h"
#include "misc.h"

void __assert(int value) {
    if (!value) {
        exit(ERR_ASSERT);
    }
}
