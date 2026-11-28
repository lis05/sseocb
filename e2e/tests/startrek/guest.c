#include <common.h>

extern int startrek_main(void);

void _start(void) {
    startrek_main();
    exit(0);
}
