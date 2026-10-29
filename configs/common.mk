# configs/common.mk — shared LLVM toolchain + test harness paths
LLVM_PREFIX ?= /opt/homebrew/opt/llvm
LLVM_BINDIR := $(LLVM_PREFIX)/bin

# LLVM toolchain
CC      := $(LLVM_BINDIR)/clang
CXX     := $(LLVM_BINDIR)/clang
LD      := /opt/homebrew/opt/lld/bin/ld.lld
AR      := $(LLVM_BINDIR)/llvm-ar
OBJCOPY := $(LLVM_BINDIR)/llvm-objcopy
OBJDUMP := $(LLVM_BINDIR)/llvm-objdump
READELF := $(LLVM_BINDIR)/llvm-readelf
SIZE    := $(LLVM_BINDIR)/llvm-size
NM      := $(LLVM_BINDIR)/llvm-nm
STRIP   := $(LLVM_BINDIR)/llvm-strip
LLDB    := $(LLVM_BINDIR)/lldb

MOOSK_DEBUG ?= 0

LLVM_BUILD ?= ../llvm-project/build/rel+deb
LINUX      ?= ../linux
DTC        ?= $(LINUX)/scripts/dtc/dtc

# shared compile flags (kernel + lib/moosk + user; C++ is the one true
# language now: C is only kept for the userspace asm/crt0 sources)
OPT   ?= O2
WARNFLAGS  := -Wall -Wextra -Werror
BASEFLAGS  := $(WARNFLAGS) -$(OPT) -g -ffreestanding -fno-builtin \
              -fno-stack-protector
CXXSTDFLAGS := -fno-exceptions -fno-rtti -fno-threadsafe-statics -nostdinc++
COMMON_CXXFLAGS := -std=c++23 $(BASEFLAGS) $(CXXSTDFLAGS)
