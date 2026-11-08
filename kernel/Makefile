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
                 -Iarch/$(ARCH) -I. -I$(BUILD) -I../lib/moosk -I../wasm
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
CSRCS := $(wildcard *.cc) \
         $(wildcard arch/$(ARCH)/*.cc) \
         $(SRC_EXTRA)
ASSRC := $(wildcard arch/$(ARCH)/*.S)
# shared kernel/user sources (moosk allocator + printf core + global
# operator new/delete, used by moosk.hh string/buf)
SHARED := ../lib/moosk/alloc.cc ../lib/moosk/printf.cc ../lib/moosk/string.cc \
          ../lib/moosk/new.cc
# wasm runtime (validated, bounds-checked; fp modules rejected: the
# kernel has no fp support yet — TODO(fp), see wasm/interp.c).
# interp.c references the jit driver api: rv64 links the shared
# compiler + the rv64 backend (run-wasm --jit); every other arch
# links the no-backend stubs (jitstub.cc).
WASMSRC := ../wasm/decode.cc ../wasm/validate.cc ../wasm/interp.cc \
           ../wasm/wasi.cc
WASMJITOBJS :=
ifeq ($(ARCH),rv64)
WASMSRC += ../wasm/jit.cc
WASMJITOBJS := $(BUILD)/obj/wasm/arch-rv64-jit.o
WASMJITCFLAGS := -DWASM_JIT_ARCH_RV64
else ifeq ($(ARCH),arm64)
WASMSRC += ../wasm/jit.cc
WASMJITOBJS := $(BUILD)/obj/wasm/arch-arm64-jit.o
WASMJITCFLAGS := -DWASM_JIT_ARCH_ARM64
else
WASMSRC += ../wasm/jitstub.cc
endif
OBJS  := $(addprefix $(BUILD)/obj/,$(CSRCS:.cc=.o)) \
         $(addprefix $(BUILD)/obj/,$(ASSRC:.S=.o)) \
         $(patsubst %.cc,$(BUILD)/obj/shared/%.o,$(notdir $(SHARED))) \
         $(patsubst %.cc,$(BUILD)/obj/wasm/%.o,$(notdir $(WASMSRC))) \
         $(WASMJITOBJS)

# generated config macros (from the target's dhall config); every object
# that includes config.hh needs this before compiling. dhallx resolves the
# `./configs/...` inputs relative to the repo root, so run it there.
ROOT := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))/../
DHALLX ?= $(ROOT)/build/dhallx/debug/dhall
$(BUILD)/config.def: $(ROOT)/configs/def.dhall $(ROOT)/configs/schema.dhall \
                     $(ROOT)/configs/base.dhall $(ROOT)/configs/targets/$(CONFIG).dhall $(DHALLX)
	cd $(ROOT) && printf './configs/def.dhall ./configs/targets/$(CONFIG).dhall\n' | $(DHALLX) --text > $(BUILD)/config.def

$(OBJS): $(BUILD)/config.def $(BUILD)/flags.stamp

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

$(ELF): $(OBJS) arch/$(ARCH)/linker.ld
	@mkdir -p $(dir $@)
	$(LD) $(LDFLAGS) -o $@ $(OBJS)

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

# wasm runtime: no LTO (mixed-ABI trouble down that road), kernel mode
# (MOOSK_WASM_NOFP — validator rejects fp modules in this build)
WASMCFLAGS := $(filter-out -flto% -Werror,$(CXXFLAGS)) -I../wasm -DMOOSK_WASM_NOFP
$(BUILD)/obj/wasm/%.o: ../wasm/%.cc
	@mkdir -p $(dir $@)
	$(CXX) $(WASMCFLAGS) -c $< -o $@

# the arch backend shares the wasm flags plus its arch define
$(BUILD)/obj/wasm/arch-rv64-jit.o: ../wasm/arch/rv64/jit.cc
	@mkdir -p $(dir $@)
	$(CXX) $(WASMCFLAGS) $(WASMJITCFLAGS) -c $< -o $@

$(BUILD)/obj/wasm/arch-arm64-jit.o: ../wasm/arch/arm64/jit.cc
	@mkdir -p $(dir $@)
	$(CXX) $(WASMCFLAGS) $(WASMJITCFLAGS) -c $< -o $@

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
