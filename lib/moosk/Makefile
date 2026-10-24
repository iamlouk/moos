# lib/moosk — user-space support library (libmoosk.a)
CC     ?= cc
AR     ?= ar
BUILD  ?= ../build
ARCHFLAGS ?= --target=riscv64-unknown-elf

CFLAGS := $(ARCHFLAGS) -std=c11 -Wall -Wextra -Werror -O2 -g \
          -I../../kernel/include \
          -ffreestanding -fno-builtin

OBJS := $(BUILD)/lib/string.o $(BUILD)/lib/alloc.o \
         $(BUILD)/lib/provider.o

all: $(BUILD)/lib/libmoosk.a

$(BUILD)/lib/libmoosk.a: $(OBJS)
	$(AR) rcs $@ $^

$(BUILD)/lib/%.o: %.c
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $< -o $@

clean:
	rm -rf $(BUILD)

.PHONY: all clean
