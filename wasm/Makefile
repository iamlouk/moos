# wasm runtime — host build (test-moosk-wasm).
# The kernel links the same sources (wasm/{decode,validate,interp,wasi}.cc)
# through kernel/Makefile at integration time; nothing here is kernel-side.
# Artifacts land under the root build/ dir (build/wasm-host/).

CXX := $(shell command -v /opt/homebrew/opt/llvm/bin/clang++ || command -v /opt/homebrew/opt/llvm/bin/clang || echo c++)
BUILD ?= ../build/wasm-host
TOOL := $(BUILD)/test-moosk-wasm

CXXFLAGS ?= -std=c++23 -O2 -g -Wall -Wextra -Werror
CXXFLAGS += -Wno-c99-designator -Wno-missing-designated-field-initializers
CXXFLAGS += -DMOOSK_WASM_HOST -I../lib/moosk -I../lib/moosk/moosk

# JIT backend: the shared compiler (jit.cc) plus ONE arch encoder
# selected by the host architecture (link-time table/helper set);
# unsupported hosts get the no-backend stub (wasm_jit_available()==0).
HOST_ARCH := $(shell uname -m)
CORE := decode.cc validate.cc interp.cc wasi.cc
ifeq ($(HOST_ARCH),arm64)
CORE += jit.cc arch/arm64/jit.cc
CXXFLAGS += -DWASM_JIT_ARCH_ARM64
else
CORE += jitstub.cc
endif
OBJS := $(patsubst %.cc,$(BUILD)/%.o,$(CORE)) $(BUILD)/tool.o

all: $(TOOL)

$(BUILD)/%.o: %.cc wasm.hh jit.hh
	@mkdir -p $(dir $@)
	$(CXX) $(CXXFLAGS) -c $< -o $@

$(TOOL): $(OBJS)
	$(CXX) $(CXXFLAGS) -o $@ $(OBJS)

host: $(TOOL)

test: $(TOOL)
	@sh -c 'true'

clean:
	rm -rf $(BUILD)

.PHONY: all host test clean
