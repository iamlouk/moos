# Build the mooskid clang-tidy plugin (host tool) against the host LLVM.
# Invoked from the root Makefile's `tidy-plugin` target; artifacts land in
# build/tidy-plugin/ (all build artifacts live under the root build/).
#
#   make -C utils/clang-tidy-mooskid OUT=<abs out dir> LLVM_PREFIX=<prefix>
#
# The plugin leaves clang-tidy's own symbols (ClangTidyCheck & friends,
# incl. the module registry instance) undefined and resolves them from the
# clang-tidy process at dlopen time (-undefined dynamic_lookup): linking
# libclangTidy.a into the plugin would give it a SECOND registry instance
# and the module would never register.
LLVM_PREFIX ?= /opt/homebrew/opt/llvm
OUT ?= $(abspath ../../build/tidy-plugin)

CXX := $(LLVM_PREFIX)/bin/clang++
PLUGIN := $(OUT)/mooskid-tidy.so

all: $(PLUGIN)

$(PLUGIN): mooskid-tidy.cc | $(OUT)
	$(CXX) -std=c++20 -fPIC -shared -fno-rtti -O1 -w \
	  -I$(LLVM_PREFIX)/include $< -o $@ \
	  -L$(LLVM_PREFIX)/lib -lclang-cpp -lLLVM -Wl,-undefined,dynamic_lookup

$(OUT):
	mkdir -p $(OUT)

clean:
	rm -f $(PLUGIN)

.PHONY: all clean
