# user/ — guest applications, one subdir per program.
# Each subdir builds one freestanding userspace ELF (crt0.S + one .c),
# linked against libmoosk.a. The final ELF is linked DIRECTLY into
# test/fixture/bin/$(ARCH)/ so the 9p test share serves it at
# /bin/$(ARCH)/<name> — no copy step (QEMU 9p does not follow symlinks,
# so a symlink into build/ is not an option). .o files stay in build/.
CC     ?= cc
CXX    ?= clang
LD     ?= ld
BUILD  ?= ../build
ARCH   ?= rv64
ARCHFLAGS   ?= --target=riscv64-unknown-elf
LDARCHFLAGS ?= -m elf64lriscv --no-relax
FIXTURE    ?= ../test/fixture

CFLAGS := $(ARCHFLAGS) -std=c11 -Wall -Wextra -Werror -O2 -g \
          -ffreestanding -fno-builtin \
          -I../kernel/include -I../lib/moosk
CXXFLAGS := $(ARCHFLAGS) -std=c++23 -Wall -Wextra -Werror -O2 -g \
          -ffreestanding -fno-builtin -fno-exceptions -fno-rtti -nostdinc++ \
          -I../kernel/include -I../lib/moosk

LIB := $(BUILD)/lib/libmoosk.a
CRT := $(BUILD)/user/crt0.o
APPS := $(patsubst %/,%,$(sort $(dir $(wildcard */*.cc))))
BINS := $(addprefix $(FIXTURE)/bin/$(ARCH)/,$(APPS))

all: $(CRT) $(BINS)

$(BUILD)/user/crt0.o: crt0.S
	@mkdir -p $(dir $@)
	$(CC) $(ARCHFLAGS) -c $< -o $@

.SECONDEXPANSION:
# one .cc per app, named user/<name>/<name>.cc; ELF lands in the share
# ($$* in prereqs needs the second expansion pass)
$(FIXTURE)/bin/$(ARCH)/%: $(LIB) user.ld $(CRT) $$*/$$(notdir $$*).cc
	@mkdir -p $(dir $@) $(BUILD)/user
	$(CXX) $(CXXFLAGS) -c $*/$(notdir $*).cc -o $(BUILD)/user/$*.o
	$(LD) $(LDARCHFLAGS) -Tuser.ld -o $@ $(BUILD)/user/$*.o $(CRT) $(LIB)

clean:
	rm -rf $(BUILD)/user $(BUILD)/lib $(FIXTURE)/bin/$(ARCH)

.PHONY: all clean
