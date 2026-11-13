let Schema = ./schema.dhall

in  λ(cfg : Schema) →
      let t = cfg.toolchain

      let b = cfg.build

      let q = cfg.qemu

      let d = cfg.drivers

      let src_extra =
                ( if    d.uart_ns16550a
                  then  "drivers/uart/ns16550a/ns16550a.cc "
                  else  ""
                )
            ++  ( if    d.uart_ns16550a_pio
                  then  "drivers/uart/ns16550a_pio/ns16550a_pio.cc "
                  else  ""
                )
            ++  (if d.uart_pl011 then "drivers/uart/pl011/pl011.cc " else "")
            ++  (if d.virtio then "drivers/virtio/virtio.cc " else "")
            ++  (if d.virtio_mmio then "drivers/virtio/virtio_mmio.cc " else "")
            ++  (if d.virtio_pci then "drivers/virtio/virtio_pci.cc " else "")
            ++  (if d.vserial then "drivers/virtio/vserial.cc " else "")
            ++  (if d.rng then "drivers/virtio/vrng.cc " else "")
            ++  (if d.p9 then "fs/9p/9p.cc " else "")
            ++  (if d.block then "drivers/block/block.cc " else "")
            ++  (if d.virtio_blk then "drivers/virtio/vblk.cc " else "")
            ++  (if d.rust_fs then "fs/rust.cc " else "")
            ++  (if d.gpu then "drivers/virtio/vgpu.cc drivers/display/bochs-display.cc " else "")
            ++  (if d.kbd then "drivers/virtio/vkbd.cc " else "")

      let vser = merge { Some = λ(t : Text) → t, None = "" } q.vserialflags

      in  ''
          # generated from a configs/*.dhall file by `dhall text` — do not edit
          LLVM_BINDIR := $(LLVM_PREFIX)/bin
          CLANG_FORMAT ?= ${t.clang_format}
          HOST_CXX     ?= ${t.host_cxx}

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

          LINUX      ?= ${t.linux}
          DTC        ?= $(LINUX)/scripts/dtc/dtc

          CARGO       ?= ${t.rust.cargo}
          RUSTC       ?= ${t.rust.rustc}
          RUST_TARGET := ${t.rust.target}

          OPT   ?= ${if b.debug then "Og" else b.opt}
          # GNU extensions allowed in the C++ parts (e.g. C array designators)
          # -Wundef: `#if MOOSK_CFG_FOO` with FOO undefined silently evaluates
          # to 0, so a config switch that is misspelled or not rendered turns
          # the guarded code off without a word. Make that an error.
          WARNFLAGS  := -Wall -Wextra -Werror -Wundef -Wno-c99-designator -Wno-gnu
          BASEFLAGS  := $(WARNFLAGS) -$(OPT) -g -ffreestanding -fno-builtin \
                        -fno-stack-protector
          # -fno-c++-static-destructors: a freestanding kernel never runs
          # static destructors, and registering them would need __cxa_atexit
          CXXSTDFLAGS := -fno-exceptions -fno-rtti -fno-threadsafe-statics \
                         -fno-c++-static-destructors -nostdinc++
          COMMON_CXXFLAGS := -std=c++23 $(BASEFLAGS) $(CXXSTDFLAGS)

          ARCH        := ${cfg.arch}
          ARCHFLAGS   := ${cfg.archflags}
          LDARCHFLAGS := ${cfg.ldarchflags}

          # enabled driver/fs sources (compile-time gating)
          SRC_EXTRA   := ${src_extra}

          QEMU         ?= ${q.binary}
          MEM          ?= ${q.mem}
          QEMUFLAGS    := ${q.flags}
          VSERIALFLAGS := ${vser}
          ''
