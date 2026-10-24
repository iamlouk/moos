# configs/default.mk — macOS host, QEMU riscv64 virt, single core
# Apple clang lacks the RISC-V backend; Homebrew LLVM/lld provide it.
LLVM_PREFIX ?= /opt/homebrew/opt/llvm
CC := $(LLVM_PREFIX)/bin/clang
LD := /opt/homebrew/opt/lld/bin/ld.lld

# target
TARGET := riscv64-unknown-elf
ARCH   := rv64
MARCH  := rv64gc
MABI   := lp64d

# machine
QEMU      ?= qemu-system-riscv64
QEMUFLAGS := -machine virt -nographic -bios none -kernel $(BUILD)/moosk
