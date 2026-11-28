COMMON_DIR := ../../common
COMMON_MODE ?= guest
CC := ../../../scripts/clang-sseocb
CFLAGS := -Ilua-5.5.1/src -DHEAP_SIZE=65536

GUEST_SOURCES := guest.c \
	lua-5.5.1/src/lapi.c \
	lua-5.5.1/src/lcode.c \
	lua-5.5.1/src/lctype.c \
	lua-5.5.1/src/ldebug.c \
	lua-5.5.1/src/ldo.c \
	lua-5.5.1/src/ldump.c \
	lua-5.5.1/src/lfunc.c \
	lua-5.5.1/src/lgc.c \
	lua-5.5.1/src/llex.c \
	lua-5.5.1/src/lmem.c \
	lua-5.5.1/src/lobject.c \
	lua-5.5.1/src/lopcodes.c \
	lua-5.5.1/src/lparser.c \
	lua-5.5.1/src/lstate.c \
	lua-5.5.1/src/lstring.c \
	lua-5.5.1/src/ltable.c \
	lua-5.5.1/src/ltm.c \
	lua-5.5.1/src/lundump.c \
	lua-5.5.1/src/lvm.c \
	lua-5.5.1/src/lzio.c \
	lua-5.5.1/src/lauxlib.c \
	lua-5.5.1/src/lbaselib.c

NATIVE_SOURCES := $(wildcard native.c)
COMMON_SOURCES := $(wildcard $(COMMON_DIR)/*.c)

GUEST_OBJS := $(patsubst %.c,artifacts/%.guest.o,$(GUEST_SOURCES))
NATIVE_OBJS := $(patsubst %.c,artifacts/%.native.o,$(NATIVE_SOURCES))
COMMON_OBJS := $(patsubst $(COMMON_DIR)/%.c,artifacts/common/%.o,$(COMMON_SOURCES))

ifeq ($(COMMON_MODE),guest)
GUEST_MERGE_INPUTS := $(GUEST_OBJS) artifacts/common.o
NATIVE_MERGE_INPUTS := $(NATIVE_OBJS)
else
GUEST_MERGE_INPUTS := $(GUEST_OBJS)
NATIVE_MERGE_INPUTS := $(NATIVE_OBJS) artifacts/common.o
endif

TARGETS := artifacts/guest.o
ifneq ($(strip $(NATIVE_MERGE_INPUTS)),)
TARGETS += artifacts/guest-native.o
endif

.PHONY: all common clean

all: $(TARGETS)

common: artifacts/common.o

artifacts/common/%.o: $(COMMON_DIR)/%.c
	@mkdir -p $(dir $@)
	$(CC) $(COMMON_MODE) $(CFLAGS) -I$(COMMON_DIR) -I. -c $< -o $@

artifacts/common.o: $(COMMON_OBJS)
	@mkdir -p artifacts
	$(CC) $(COMMON_MODE)-merge $(CFLAGS) $^ -o $@

artifacts/%.guest.o: %.c
	@mkdir -p $(dir $@)
	$(CC) guest $(CFLAGS) -I$(COMMON_DIR) -I. -c $< -o $@

artifacts/%.native.o: %.c
	@mkdir -p $(dir $@)
	$(CC) native $(CFLAGS) -I$(COMMON_DIR) -I. -c $< -o $@

artifacts/guest.o: $(GUEST_MERGE_INPUTS)
	@mkdir -p artifacts
	$(CC) guest-merge $(CFLAGS) $(GUEST_MERGE_INPUTS) -o $@

artifacts/guest-native.o: $(NATIVE_MERGE_INPUTS)
	@mkdir -p artifacts
	$(CC) native-merge $(CFLAGS) $(NATIVE_MERGE_INPUTS) -o $@

clean:
	rm -rf artifacts
