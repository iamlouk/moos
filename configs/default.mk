# configs/default.mk — macOS host, QEMU riscv64 virt, single core
# Apple clang lacks the RISC-V backend; Homebrew LLVM/lld provide it.
LLVM_PREFIX ?= /opt/homebrew/opt/llvm
LLVM_BINDIR := $(LLVM_PREFIX)/bin

# LLVM toolchain
CC      := $(LLVM_BINDIR)/clang
LD      := /opt/homebrew/opt/lld/bin/ld.lld
OBJCOPY := $(LLVM_BINDIR)/llvm-objcopy
OBJDUMP := $(LLVM_BINDIR)/llvm-objdump
READELF := $(LLVM_BINDIR)/llvm-readelf
SIZE    := $(LLVM_BINDIR)/llvm-size
NM      := $(LLVM_BINDIR)/llvm-nm
STRIP   := $(LLVM_BINDIR)/llvm-strip
LLDB    := $(LLVM_BINDIR)/lldb

# target
TARGET := riscv64-unknown-elf
ARCH   := rv64
MARCH  := rv64gc
MABI   := lp64d

# machine
QEMU      ?= qemu-system-riscv64
QEMUFLAGS := -machine virt -nographic -bios none -kernel $(BUILD)/moosk
