# kernel/ — builds moosk. All vars come from the root Makefile via configs/.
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
TARGET  ?= riscv64-unknown-elf
MARCH   ?= rv64gc
MABI    ?= lp64d

LTO     ?= thin

ARCHFLAGS := --target=$(TARGET) -march=$(MARCH) -mabi=$(MABI) -mcmodel=medany
CFLAGS  := $(ARCHFLAGS) -std=c11 -Wall -Wextra -Werror -O2 -g \
           -flto=$(LTO) \
           -ffreestanding -fno-builtin -fno-stack-protector \
           -I. -Iarch/$(ARCH) -Iinclude
LDFLAGS := -m elf64lriscv --no-relax -Tarch/$(ARCH)/linker.ld

CSRCS := $(wildcard *.c) \
         $(wildcard arch/$(ARCH)/*.c) \
         $(wildcard drivers/*/*/*.c)
OBJS  := $(addprefix $(BUILD)/obj/,$(CSRCS:.c=.o)) \
         $(BUILD)/obj/arch/$(ARCH)/start.o
ELF   := $(BUILD)/moosk

all: $(ELF)

$(ELF): $(OBJS) arch/$(ARCH)/linker.ld
	@mkdir -p $(dir $@)
	$(LD) $(LDFLAGS) -o $@ $(OBJS)

$(BUILD)/obj/%.o: %.c
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/obj/arch/$(ARCH)/start.o: arch/$(ARCH)/start.S
	@mkdir -p $(dir $@)
	$(CC) $(ARCHFLAGS) -c $< -o $@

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
