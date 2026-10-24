# moos — minimal OS, RV64G + AArch64
#
# dev loop:
#   make                    build + dtb + test ALL targets in TARGETS
#   make CONFIG=aarch64-qemu run    single-target focus
#   make test CONFIG=rv64-qemu      test one target only
CONFIG ?= rv64-qemu
TARGETS ?= rv64-qemu aarch64-qemu

# focus a single target when CONFIG is given on the command line
ifeq ($(origin CONFIG),command line)
TARGETS := $(CONFIG)
endif

BUILD := $(CURDIR)/build/$(CONFIG)
include configs/$(CONFIG).mk


KERNELARGS := CC='$(CC)' LD='$(LD)' OBJCOPY='$(OBJCOPY)' OBJDUMP='$(OBJDUMP)' \
              READELF='$(READELF)' SIZE='$(SIZE)' NM='$(NM)' STRIP='$(STRIP)' \
              ARCH='$(ARCH)' ARCHFLAGS='$(ARCHFLAGS)' \
              LDARCHFLAGS='$(LDARCHFLAGS)' MOOSK_DEBUG='$(MOOSK_DEBUG)' \
              BUILD='$(BUILD)'

all: $(addprefix all-,$(TARGETS))

all-%:
	$(MAKE) CONFIG=$* build

# guest user-space: lib/moosk support library + user/ programs
user: $(addprefix user-,$(TARGETS))

user-%:
	$(MAKE) CONFIG=$* user-build

user-build:
	$(MAKE) -C lib/moosk CC='$(CC)' AR='$(AR)' ARCHFLAGS='$(ARCHFLAGS)' \
	  BUILD='$(BUILD)'
	$(MAKE) -C user CC='$(CC)' LD='$(LD)' ARCH='$(ARCH)' \
	  ARCHFLAGS='$(ARCHFLAGS)' \
	  LDARCHFLAGS='$(LDARCHFLAGS)' BUILD='$(BUILD)'

build:
	$(MAKE) -C kernel $(KERNELARGS)

# boot dtb: custom per-target dts, built with Linux's dtc
$(BUILD)/moos.dtb: test/dts/$(CONFIG).dts
	@mkdir -p $(dir $@)
	$(DTC) -I dts -O dtb -o $@ $<

dtb: $(BUILD)/moos.dtb

dtb-all: $(addprefix dtb-,$(TARGETS))

dtb-%:
	$(MAKE) CONFIG=$* dtb

# interactive boot: second shell telnets to localhost:4545 (rv64) / 4546 (arm64)
run: build
	$(QEMU) $(QEMUFLAGS) $(VSERIALFLAGS)

# terminal 1: make gdb   — QEMU suspended, gdbstub on localhost:1234
# terminal 2: make lldb
gdb: build
	$(QEMU) $(QEMUFLAGS) -s -S

lldb:
	$(LLDB) $(BUILD)/moosk -o 'gdb-remote localhost:1234'

size disasm headers symbols: build
	$(MAKE) -C kernel $(KERNELARGS) $@

# ---- test harness ----
# testenv: one line per target: arch|qemu|flags|dtb (read by test/run.sh)
build/testenv: $(addprefix all-,$(TARGETS)) $(addprefix dtb-,$(TARGETS))
	@mkdir -p $(dir $@)
	@: > $@
	@for t in $(TARGETS); do \
		$(MAKE) -s CONFIG=$$t envline >> $@; \
	done

envline:
	@printf '%s|%s|%s|%s\n' '$(ARCH)' '$(QEMU)' '$(QEMUFLAGS)' '$(BUILD)/moos.dtb'

# user binaries land in test/fixture/bin/<arch>/ (served by the 9p share)
test: build/testenv user
	$(LLVM_BUILD)/bin/llvm-lit -q test/

analyze:
	$(MAKE) -C kernel analyze $(KERNELARGS)

fmt:
	find kernel \( -name '*.c' -o -name '*.h' \) -print0 | xargs -0 $(LLVM_BINDIR)/clang-format -i

clean:
	$(MAKE) -C kernel BUILD='$(BUILD)' clean

clean-all:
	rm -rf $(CURDIR)/build $(CURDIR)/test/fixture/bin

.PHONY: all user build dtb dtb-all run gdb lldb size disasm headers symbols test fmt clean clean-all
