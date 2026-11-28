#include <common.h>
#include "defs.h"
#include "data.h"
#include "protos.h"

void _start(void) {
    init_hash();
    init_board();
    open_book();

    printf("--- TSCP Chess Engine Test ---\n");
    print_board();

    /* Test 1: Opening Book Move */
    int bm = book_move();
    move m;
    m.u = bm;
    printf("Book move: %s\n", move_str(m.b));

    /* Test 2: Search Depth 2 */
    close_book();
    max_time = 1000000;
    max_depth = 1;
    think(1);
    printf("Nodes searched: %d\n", nodes);
    printf("Best move: %s\n", move_str(pv[0][0].b));

    exit(0);
}
