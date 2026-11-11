# kernel/ — builds moosk. Vars come from the root Makefile via configs/.
CC      ?= cc
CXX     ?= clang
LD      ?= ld
OBJCOPY ?= objcopy
OBJDUMP ?= objdump
READELF ?= readelf
SIZE    ?= size
NM      ?= nm
STRIP   ?= strip
# BUILD must be the absolute per-target dir exported by the root Makefile;
# all generated files (config.mk, config.def, flags.stamp) live under it.
ifeq ($(BUILD),)
$(error BUILD not set — invoke from the root Makefile)
endif
ARCH    ?= rv64
ARCHFLAGS    ?= --target=riscv64-unknown-elf
LDARCHFLAGS  ?= -m elf64lriscv --no-relax
MOOSK_DEBUG  ?= 1

LTO    ?= thin

.DEFAULT_GOAL := all

COMMON_KERNEL := $(ARCHFLAGS) -flto=$(LTO) -MMD -MP \
                 -DMOOSK_DEBUG=$(MOOSK_DEBUG) -Wthread-safety \
                 -DCBINDGEN_FEATURE_KERNEL \
                 -Iarch/$(ARCH) -I. -I$(BUILD) -I../lib/moosk
CXXFLAGS := $(COMMON_CXXFLAGS) $(COMMON_KERNEL)
LDFLAGS := $(LDARCHFLAGS) -Tarch/$(ARCH)/linker.ld

# SRC_EXTRA comes from the generated config.mk (drivers gated at compile
# time via the dhall config); fall back to everything if unset.
# virtio_pci.cc is x86_64-only (#error elsewhere) — include it in the
# fallback only on x86_64.
SRC_EXTRA ?= drivers/uart/ns16550a/ns16550a.cc drivers/uart/ns16550a_pio/ns16550a_pio.cc \
            drivers/uart/pl011/pl011.cc drivers/virtio/virtio.cc drivers/virtio/virtio_mmio.cc \
            drivers/virtio/vserial.cc fs/9p/9p.cc \
            $(if $(filter x86_64,$(ARCH)),drivers/virtio/virtio_pci.cc)
# fs/fs.cc holds the generic VFS shell cmds (ls/cat/mkdir/write/rm): always in
CSRCS := $(wildcard *.cc) \
         fs/fs.cc \
         $(wildcard arch/$(ARCH)/*.cc) \
         $(SRC_EXTRA)
ASSRC := $(wildcard arch/$(ARCH)/*.S)
# shared kernel/user sources (moosk allocator + printf core + global
# operator new/delete, used by moosk.hh string/buf)
SHARED := ../lib/moosk/alloc.cc ../lib/moosk/printf.cc ../lib/moosk/string.cc \
          ../lib/moosk/new.cc
# wasm engine: the nostd Rust staticlib (wasm/ crate, built by the root
# Makefile's wasm-kernel target into $(BUILD)/wasm-kernel/ + wasm.h)
WASM_A := $(BUILD)/wasm-kernel/libmoos_wasm.a
# FS crate: the nostd Rust staticlib (lib/fs, built by the root Makefile's
# fs-kernel target into $(BUILD)/fs-kernel/ + fs.h)
FS_A := $(BUILD)/fs-kernel/libmoos_fs.a
OBJS  := $(addprefix $(BUILD)/obj/,$(CSRCS:.cc=.o)) \
         $(addprefix $(BUILD)/obj/,$(ASSRC:.S=.o)) \
         $(patsubst %.cc,$(BUILD)/obj/shared/%.o,$(notdir $(SHARED)))

# generated config macros (from the target's dhall config); every object
# that includes config.hh needs this before compiling. dhallx resolves the
# `./configs/...` inputs relative to the repo root, so run it there.
ROOT := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))/../
DHALLX ?= $(ROOT)/build/dhallx/debug/dhall
$(BUILD)/config.def: $(ROOT)/configs/def.dhall $(ROOT)/configs/schema.dhall \
                     $(ROOT)/configs/base.dhall $(ROOT)/configs/targets/$(CONFIG).dhall $(DHALLX)
	cd $(ROOT) && printf './configs/def.dhall ./configs/targets/$(CONFIG).dhall\n' | $(DHALLX) --text > $(BUILD)/config.def

# generated headers (cbindgen) are prerequisites too: editing wasm/kernel.rs
# or lib/fs/kernel.rs must rebuild every object that includes wasm.h/fs.h
$(OBJS): $(BUILD)/config.def $(BUILD)/flags.stamp $(BUILD)/wasm.h $(BUILD)/fs.h

# rebuild everything when the compile flags change (stamp mtime only
# moves when the flags string actually differs)
$(BUILD)/flags.stamp: $(BUILD)/config.mk
	@mkdir -p $(BUILD)
	@printf '%s' '$(CXXFLAGS)' | cmp -s - $@ || printf '%s' '$(CXXFLAGS)' > $@
DEPS  := $(OBJS:.o=.d)
ELF   := $(BUILD)/moosk
# x86_64 boots as a FLAT multiboot image (the ELF is 64-bit; qemu's
# multiboot loader only takes ELF32 or the a.out-kludge flat form)
ifeq ($(ARCH),x86_64)
IMAGES := $(BUILD)/moosk.bin
else
IMAGES :=
endif

all: $(ELF) $(IMAGES)

-include $(DEPS)

$(ELF): $(OBJS) $(WASM_A) $(FS_A) arch/$(ARCH)/linker.ld
	@mkdir -p $(dir $@)
	$(LD) $(LDFLAGS) -o $@ $(OBJS) $(WASM_A) $(FS_A)

$(BUILD)/moosk.bin: $(ELF)
	$(OBJCOPY) -O binary $(ELF) $@

$(BUILD)/obj/%.o: %.cc
	@mkdir -p $(dir $@)
	$(CXX) $(CXXFLAGS) -c $< -o $@

$(BUILD)/obj/%.o: %.S
	@mkdir -p $(dir $@)
	$(CC) $(ARCHFLAGS) -MMD -MP -c $< -o $@

$(BUILD)/obj/shared/%.o: ../lib/moosk/%.cc
	@mkdir -p $(dir $@)
	$(CXX) $(CXXFLAGS) -c $< -o $@

size: $(ELF)
	$(SIZE) $(ELF)

disasm: $(ELF)
	$(OBJDUMP) -d --no-show-raw-insn $(ELF)

headers: $(ELF)
	$(READELF) -hl $(ELF)

symbols: $(ELF)
	$(NM) $(ELF)

clean:
	rm -rf $(BUILD)

.PHONY: all size disasm headers symbols clean

# clang static analyzer over the kernel sources (malloc checker picks
# up the ownership_* attrs in moosk/attrs.h)
analyze:
	@for f in $(CSRCS) $(SHARED); do \
	  $(CC) --analyze -Xanalyzer -analyzer-output=text \
	    $(filter-out -flto% -Werror -MMD -MP,$(CXXFLAGS)) $$f 2>&1 \
	    | grep -E "warning|error"; true; \
	done
	@echo "analyze: done (no output above = clean)"
.PHONY: analyze
