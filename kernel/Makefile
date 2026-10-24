# kernel/ — builds moosk. All vars come from the root Makefile via configs/.
CC      ?= cc
LD      ?= ld
BUILD   ?= ../build
ARCH    ?= rv64
TARGET  ?= riscv64-unknown-elf
MARCH   ?= rv64gc
MABI    ?= lp64d

ARCHFLAGS := --target=$(TARGET) -march=$(MARCH) -mabi=$(MABI) -mcmodel=medany
CFLAGS  := $(ARCHFLAGS) -std=c11 -Wall -Wextra -Werror -O2 \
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

clean:
	rm -rf $(BUILD)

.PHONY: all clean
