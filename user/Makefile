# user/ — guest applications, one subdir per program.
# Each subdir builds one freestanding userspace ELF (crt0.S + one .c),
# linked against libmoosk.a. The final ELF is linked DIRECTLY into
# tests/fixture/bin/$(ARCH)/ so the 9p test share serves it at
# /bin/$(ARCH)/<name> — no copy step (QEMU 9p does not follow symlinks,
# so a symlink into build/ is not an option). .o files stay in build/.
CC     ?= cc
CXX    ?= clang
LD     ?= ld
BUILD  ?= ../build
ARCH   ?= rv64
ARCHFLAGS   ?= --target=riscv64-unknown-elf
LDARCHFLAGS ?= -m elf64lriscv --no-relax
FIXTURE    ?= ../tests/fixture

.DEFAULT_GOAL := all

# -Wthread-safety (enforced via -Werror in COMMON_CXXFLAGS): same
# annotation analysis as the kernel lib (moosk/attrs.hh is shared)
# -MMD -MP: header dependencies, so a change to moosk.hh or userlib.hh
# rebuilds the apps instead of leaving stale ELFs in the 9p share.
COMMON_USER := $(ARCHFLAGS) -Wthread-safety -MMD -MP \
               -I../lib/moosk
CXXFLAGS := $(COMMON_CXXFLAGS) $(COMMON_USER)

LIB := $(BUILD)/lib/libmoosk.a
CRT := $(BUILD)/user/crt0.o
# snake-wasm/ is NOT an ELF user app: it is a freestanding wasm32 module
# (built below into the share root, arch-independent)
APPS := $(filter-out snake-wasm,$(patsubst %/,%,$(sort $(dir $(wildcard */*.cc)))))
BINS := $(addprefix $(FIXTURE)/bin/$(ARCH)/,$(APPS))
WASM_APP := $(FIXTURE)/bin/snake-wasm.wasm

# rebuild everything when the compile flags change (stamp mtime only moves
# when the flags string actually differs) — avoids stale objects with a
# different ABI after config edits
$(BUILD)/user-flags.stamp: $(BUILD)/config.mk
	@mkdir -p $(BUILD)
	@printf '%s' '$(CXXFLAGS) $(ARCHFLAGS) $(LDARCHFLAGS)' | cmp -s - $@ || \
	  printf '%s' '$(CXXFLAGS) $(ARCHFLAGS) $(LDARCHFLAGS)' > $@

all: $(CRT) $(BINS) $(WASM_APP)

$(CRT) $(BINS): $(BUILD)/user-flags.stamp

# freestanding wasm32 module (clang wasm backend, no crt/libc), served by
# the 9p share at /bin/snake-wasm.wasm and run via `run-wasm`
$(WASM_APP): snake-wasm/snake-wasm.cc
	@mkdir -p $(dir $@)
	$(CXX) --target=wasm32-unknown-unknown -O2 -g -nostdlib \
	  -Wl,--no-entry -Wl,--export=_start -o $@ $<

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

# the .d files are written next to the .o by -MMD
-include $(BUILD)/user/*.d

clean:
	rm -rf $(BUILD)/user $(BUILD)/lib $(FIXTURE)/bin/$(ARCH) $(WASM_APP)

.PHONY: all clean
