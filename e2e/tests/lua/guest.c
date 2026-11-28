#include "lua.h"
#include "lualib.h"
#include "lauxlib.h"
#include <common.h>

void _start(void) {
    lua_State *L = luaL_newstate();
    if (!L) {
        uart_puts("failed to create lua state\n");
        exit(1);
    }
    luaL_requiref(L, "_G", luaopen_base, 1);
    lua_pop(L, 1);

    const char *code =
        "local function work(n)\n"
        "  local s = 0\n"
        "  for i = 1, n do\n"
        "    s = (s + i * 3) % 10007\n"
        "  end\n"
        "  return s\n"
        "end\n"
        "work(3300)\n"
        "for i = 1, 10 do print(i) end\n";

    if (luaL_dostring(L, code) != LUA_OK) {
        const char *err = lua_tostring(L, -1);
        uart_puts("lua error: ");
        if (err) {
            uart_puts(err);
        }
        uart_puts("\n");
        exit(1);
    }

    lua_close(L);
    exit(0);
}
