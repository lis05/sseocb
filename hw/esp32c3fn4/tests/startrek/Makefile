HW_COMMON_DIR := ../../common
REPO_ROOT := ../../../..
E2E_COMMON_DIR := $(REPO_ROOT)/e2e/common
COMMON_MODE ?= guest
CC := $(REPO_ROOT)/scripts/clang-sseocb

INCLUDES := -I$(E2E_COMMON_DIR) -I$(HW_COMMON_DIR) -I.

PLATFORM_SOURCES := $(HW_COMMON_DIR)/platform.c
GUEST_SOURCES ?= $(wildcard *.c)
NATIVE_SOURCES ?= $(wildcard native.c)
COMMON_SOURCES := $(wildcard $(E2E_COMMON_DIR)/*.c)

PLATFORM_OBJS := artifacts/platform.$(COMMON_MODE).o
GUEST_OBJS := $(patsubst %.c,artifacts/%.guest.o,$(GUEST_SOURCES))
NATIVE_OBJS := $(patsubst %.c,artifacts/%.native.o,$(NATIVE_SOURCES))
COMMON_OBJS := $(patsubst $(E2E_COMMON_DIR)/%.c,artifacts/common/%.o,$(COMMON_SOURCES))

# common.o bundles e2e/common with hardware platform.o (overriding weak serial stubs)
COMMON_MERGE_INPUTS := $(COMMON_OBJS) $(PLATFORM_OBJS)

ifeq ($(COMMON_MODE),guest)
GUEST_MERGE_INPUTS := $(GUEST_OBJS) artifacts/common.o
NATIVE_MERGE_INPUTS := $(NATIVE_OBJS)
else
GUEST_MERGE_INPUTS := $(GUEST_OBJS)
NATIVE_MERGE_INPUTS := $(NATIVE_OBJS) artifacts/common.o
endif

TARGETS := artifacts/common.o
ifneq ($(strip $(GUEST_SOURCES)),)
TARGETS += artifacts/guest.o
endif
ifneq ($(strip $(NATIVE_MERGE_INPUTS)),)
TARGETS += artifacts/guest-native.o
endif

.PHONY: all common clean

all: $(TARGETS)

common: artifacts/common.o

artifacts/common/%.o: $(E2E_COMMON_DIR)/%.c
	@mkdir -p $(dir $@)
	$(CC) $(COMMON_MODE) $(INCLUDES) -c $< -o $@

artifacts/platform.$(COMMON_MODE).o: $(PLATFORM_SOURCES)
	@mkdir -p artifacts
	$(CC) $(COMMON_MODE) $(INCLUDES) -c $< -o $@

artifacts/common.o: $(COMMON_MERGE_INPUTS)
	@mkdir -p artifacts
	$(CC) $(COMMON_MODE)-merge $^ -o $@

artifacts/%.guest.o: %.c
	@mkdir -p $(dir $@)
	$(CC) guest $(INCLUDES) -c $< -o $@

artifacts/%.native.o: %.c
	@mkdir -p $(dir $@)
	$(CC) native $(INCLUDES) -c $< -o $@

ifneq ($(strip $(GUEST_SOURCES)),)
artifacts/guest.o: $(GUEST_MERGE_INPUTS)
	@mkdir -p artifacts
	$(CC) guest-merge $(GUEST_MERGE_INPUTS) -o $@
endif

ifneq ($(strip $(NATIVE_MERGE_INPUTS)),)
artifacts/guest-native.o: $(NATIVE_MERGE_INPUTS)
	@mkdir -p artifacts
	$(CC) native-merge $(NATIVE_MERGE_INPUTS) -o $@
endif

clean:
	rm -rf artifacts
