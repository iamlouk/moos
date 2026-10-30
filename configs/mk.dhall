let Schema = ./schema.dhall
in
  λ(cfg : Schema) ->
    let t = cfg.toolchain
    let b = cfg.build
    let q = cfg.qemu
    -- driver groups mapped to their source dirs; disabled groups are not
    -- compiled at all (kernel/Makefile globs only the dirs listed here)
    let d = cfg.drivers
    let enabled_dirs =
          (if d.virtio then "drivers/virtio " else "")
          ++ (if d.uart then "drivers/uart " else "")
          ++ (if d.p9 then "fs/9p " else "")
    in
      ''
      # generated from a configs/*.dhall file by `dhall text` — do not edit
      LLVM_PREFIX ?= ${t.llvm_prefix}
      LLVM_BINDIR := $(LLVM_PREFIX)/bin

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

      MOOSK_DEBUG ?= ${if b.debug then "1" else "0"}

      LLVM_BUILD ?= ${t.llvm_build}
      LINUX      ?= ${t.linux}
      DTC        ?= $(LINUX)/scripts/dtc/dtc

      OPT   ?= ${b.opt}
      WARNFLAGS  := -Wall -Wextra -Werror
      BASEFLAGS  := $(WARNFLAGS) -$(OPT) -g -ffreestanding -fno-builtin \
                    -fno-stack-protector
      CXXSTDFLAGS := -fno-exceptions -fno-rtti -fno-threadsafe-statics -nostdinc++
      COMMON_CXXFLAGS := -std=c++23 $(BASEFLAGS) $(CXXSTDFLAGS)

      ARCH        := ${cfg.arch}
      ARCHFLAGS   := ${cfg.archflags}
      LDARCHFLAGS := ${cfg.ldarchflags}

      # enabled driver/fs source dirs (compile-time gating)
      SRC_DIRS    := ${enabled_dirs}

      QEMU         ?= ${q.binary}
      MEM          ?= ${q.mem}
      QEMUFLAGS    := ${q.flags}
      VSERIALFLAGS := ${q.vserialflags}
      ''
