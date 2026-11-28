#include <common.h>
#include "partcl/tcl.c"

void _start() {
    struct tcl tcl;
    const char *s =
        "set i 1\n"
        "while {<= $i 10} {\n"
        "    puts $i\n"
        "    set i [+ $i 1]\n"
        "}\n";

    tcl_init(&tcl);
    tcl_eval(&tcl, s, strlen(s) + 1);
    tcl_destroy(&tcl);
    exit(0);
}
