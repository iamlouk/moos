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

CFLAGS  := $(ARCHFLAGS) -std=c11 -Wall -Wextra -Werror -Og -g \
           -flto=$(LTO) \
           -ffreestanding -fno-builtin -fno-stack-protector \
           -MMD -MP \
           -DMOOSK_DEBUG=$(MOOSK_DEBUG) \
           -Iarch/$(ARCH) -I. -Iinclude
LDFLAGS := $(LDARCHFLAGS) -Tarch/$(ARCH)/linker.ld

CSRCS := $(wildcard *.c) \
         $(wildcard arch/$(ARCH)/*.c) \
         $(wildcard drivers/*/*.c drivers/*/*/*.c) \
         $(wildcard fs/*/*.c fs/*/*/*.c)
ASSRC := $(wildcard arch/$(ARCH)/*.S)
# shared kernel/user sources (moosk allocator + printf core)
SHARED := ../lib/moosk/alloc.c ../lib/moosk/printf.c ../lib/moosk/string.c
OBJS  := $(addprefix $(BUILD)/obj/,$(CSRCS:.c=.o)) \
         $(addprefix $(BUILD)/obj/,$(ASSRC:.S=.o)) \
         $(patsubst %.c,$(BUILD)/obj/shared/%.o,$(notdir $(SHARED)))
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
