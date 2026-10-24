# apps/ — guest applications, freestanding userspace ELFs.
# Vars come from the root Makefile via configs/.
CC     ?= cc
LD     ?= ld
BUILD  ?= ../build
ARCHFLAGS   ?= --target=riscv64-unknown-elf
LDARCHFLAGS ?= -m elf64lriscv --no-relax

CFLAGS := $(ARCHFLAGS) -std=c11 -Wall -Wextra -Werror -O2 -g \
          -ffreestanding -fno-builtin -I../kernel/include

APPS := hello

all: $(addprefix $(BUILD)/apps/,$(APPS))

$(BUILD)/apps/%: %.c apps.ld
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $< -o $(BUILD)/apps/$*.o
	$(LD) $(LDARCHFLAGS) -Tapps.ld -o $@ $(BUILD)/apps/$*.o

clean:
	rm -rf $(BUILD)

.PHONY: all clean
