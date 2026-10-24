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

# target — gc already implies C, Zicsr, Zifencei; _b adds the bitmanip
# bundle (zba/zbb/zbc/zbs). S-mode with Sv48 MMU ships by default on
# QEMU virt's rv64 CPU.
TARGET := riscv64-unknown-elf
ARCH   := rv64
MARCH  := rv64gc_b_zicsr_zifencei
MABI   := lp64d

# machine
QEMU      ?= qemu-system-riscv64
QEMUFLAGS := -machine virt -cpu rv64,zba=true,zbb=true,zbc=true,zbs=true \
             -smp 1 -nographic -bios none -kernel $(BUILD)/moosk
