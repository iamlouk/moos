# user/ — guest applications, one subdir per program.
# Each subdir builds one freestanding userspace ELF, linked against
# libmoosk.a (libc helpers + buddy malloc) with entry _start.
CC     ?= cc
LD     ?= ld
BUILD  ?= ../build
ARCHFLAGS   ?= --target=riscv64-unknown-elf
LDARCHFLAGS ?= -m elf64lriscv --no-relax

CFLAGS := $(ARCHFLAGS) -std=c11 -Wall -Wextra -Werror -O2 -g \
          -ffreestanding -fno-builtin \
          -I../kernel/include -I../lib/moosk

LIB := $(BUILD)/lib/libmoosk.a
APPS := $(patsubst %/,%,$(sort $(dir $(wildcard */*.c))))

all: $(addprefix $(BUILD)/user/,$(APPS))

# one .c per app, named user/<name>/<name>.c
$(BUILD)/user/%: $(LIB) user.ld
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $*/$(notdir $*).c -o $(BUILD)/user/$*.o
	$(LD) $(LDARCHFLAGS) -Tuser.ld -o $@ $(BUILD)/user/$*.o $(LIB)

clean:
	rm -rf $(BUILD)

.PHONY: all clean
