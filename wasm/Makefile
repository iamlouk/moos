# wasm runtime — host build (test-moosk-wasm).
# The kernel links the same sources (wasm/{decode,validate,interp,wasi}.c)
# through kernel/Makefile at integration time; nothing here is kernel-side.

CC := $(shell command -v /opt/homebrew/opt/llvm/bin/clang || echo cc)
BUILD := build
TOOL := $(BUILD)/test-moosk-wasm

CFLAGS ?= -std=c11 -O2 -g -Wall -Wextra -Werror
CFLAGS += -DMOOSK_WASM_HOST

# JIT backend: the shared compiler (jit.c) plus ONE arch encoder
# selected by the host architecture (link-time table/helper set);
# unsupported hosts get the no-backend stub (wasm_jit_available()==0).
HOST_ARCH := $(shell uname -m)
CORE := decode.c validate.c interp.c wasi.c
ifeq ($(HOST_ARCH),arm64)
CORE += jit.c arch/arm64/jit.c
CFLAGS += -DWASM_JIT_ARCH_ARM64
else
CORE += jitstub.c
endif
OBJS := $(patsubst %.c,$(BUILD)/%.o,$(CORE)) $(BUILD)/tool.o

all: $(TOOL)

$(BUILD)/%.o: %.c wasm.h jit.h
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $< -o $@

$(TOOL): $(OBJS)
	$(CC) $(CFLAGS) -o $@ $(OBJS)

host: $(TOOL)

test: $(TOOL)
	@sh -c 'true'

clean:
	rm -rf $(BUILD)

.PHONY: all host test clean
