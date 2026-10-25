# kernel/ — builds moosk. Vars come from the root Makefile via configs/.
CC      ?= cc
LD      ?= ld
OBJCOPY ?= objcopy
OBJDUMP ?= objdump
READELF ?= readelf
SIZE    ?= size
NM      ?= nm
STRIP   ?= strip
BUILD   ?= ../build
ARCH    ?= rv64
ARCHFLAGS    ?= --target=riscv64-unknown-elf
LDARCHFLAGS  ?= -m elf64lriscv --no-relax
MOOSK_DEBUG  ?= 0

LTO    ?= thin

CFLAGS  := $(ARCHFLAGS) -std=c11 -Wall -Wextra -Werror -O2 -g \
           -flto=$(LTO) \
           -ffreestanding -fno-builtin -fno-stack-protector \
           -MMD -MP \
           -DMOOSK_DEBUG=$(MOOSK_DEBUG) \
           -Iarch/$(ARCH) -I. -Iinclude -I../wasm
LDFLAGS := $(LDARCHFLAGS) -Tarch/$(ARCH)/linker.ld

CSRCS := $(wildcard *.c) \
         $(wildcard arch/$(ARCH)/*.c) \
         $(wildcard drivers/*/*.c drivers/*/*/*.c) \
         $(wildcard fs/*/*.c fs/*/*/*.c)
ASSRC := $(wildcard arch/$(ARCH)/*.S)
# shared kernel/user sources (moosk allocator + printf core)
SHARED := ../lib/moosk/alloc.c ../lib/moosk/printf.c ../lib/moosk/string.c
# wasm runtime (validated, bounds-checked; fp modules rejected: the
# kernel has no fp support yet — TODO(fp), see wasm/interp.c).
# interp.c references the jit driver api: rv64 links the shared
# compiler + the rv64 backend (run-wasm --jit); every other arch
# links the no-backend stubs (jitstub.c).
WASMSRC := ../wasm/decode.c ../wasm/validate.c ../wasm/interp.c \
           ../wasm/wasi.c
WASMJITOBJS :=
ifeq ($(ARCH),rv64)
WASMSRC += ../wasm/jit.c
WASMJITOBJS := $(BUILD)/obj/wasm/arch-rv64-jit.o
WASMJITCFLAGS := -DWASM_JIT_ARCH_RV64
else ifeq ($(ARCH),arm64)
WASMSRC += ../wasm/jit.c
WASMJITOBJS := $(BUILD)/obj/wasm/arch-arm64-jit.o
WASMJITCFLAGS := -DWASM_JIT_ARCH_ARM64
else
WASMSRC += ../wasm/jitstub.c
endif
OBJS  := $(addprefix $(BUILD)/obj/,$(CSRCS:.c=.o)) \
         $(addprefix $(BUILD)/obj/,$(ASSRC:.S=.o)) \
         $(patsubst %.c,$(BUILD)/obj/shared/%.o,$(notdir $(SHARED))) \
         $(patsubst %.c,$(BUILD)/obj/wasm/%.o,$(notdir $(WASMSRC))) \
         $(WASMJITOBJS)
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

$(BUILD)/obj/%.o: %.c
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/obj/%.o: %.S
	@mkdir -p $(dir $@)
	$(CC) $(ARCHFLAGS) -MMD -MP -c $< -o $@

$(BUILD)/obj/shared/%.o: ../lib/moosk/%.c
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $< -o $@

# wasm runtime: no LTO (mixed-ABI trouble down that road), kernel mode
# (MOOSK_WASM_NOFP — validator rejects fp modules in this build)
WASMCFLAGS := $(filter-out -flto=%,$(CFLAGS)) -I../wasm -DMOOSK_WASM_NOFP
$(BUILD)/obj/wasm/%.o: ../wasm/%.c
	@mkdir -p $(dir $@)
	$(CC) $(WASMCFLAGS) -c $< -o $@

# the arch backend shares the wasm flags plus its arch define
$(BUILD)/obj/wasm/arch-rv64-jit.o: ../wasm/arch/rv64/jit.c
	@mkdir -p $(dir $@)
	$(CC) $(WASMCFLAGS) $(WASMJITCFLAGS) -c $< -o $@

$(BUILD)/obj/wasm/arch-arm64-jit.o: ../wasm/arch/arm64/jit.c
	@mkdir -p $(dir $@)
	$(CC) $(WASMCFLAGS) $(WASMJITCFLAGS) -c $< -o $@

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
	    $(filter-out -flto% -Werror -MMD -MP,$(CFLAGS)) $$f 2>&1 \
	    | grep -E "warning|error"; true; \
	done
	@echo "analyze: done (no output above = clean)"
.PHONY: analyze
