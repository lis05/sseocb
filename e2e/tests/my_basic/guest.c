#include "my_basic/core/my_basic.h"
#include <common.h>

void _start() {
    uart_puts("step1\n");
	struct mb_interpreter_t* bas = NULL;

	mb_init();
    uart_puts("step2\n");
	mb_open(&bas);
    uart_puts("step3\n");
	mb_load_string(bas,
		"def step(x)\n"
		"  if x mod 2 = 0 then\n"
		"    return x / 2\n"
		"  else\n"
		"    return x * 3 + 1\n"
		"  endif\n"
		"enddef\n"
		"for i = 1 to 5\n"
		"  y = step(i)\n"
		"  if y > 10 then\n"
		"    print \"H\", y, \" \"\n"
		"  elseif y > 5 then\n"
		"    print \"M\", y, \" \"\n"
		"  else\n"
		"    print \"L\", y, \" \"\n"
		"  endif\n"
		"next\n",
		true);
	mb_run(bas, true);
	mb_close(&bas);
	mb_dispose();

    exit(0);
}
