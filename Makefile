# moos — minimal OS, RV64G + AArch64
#
# dev loop:
#   make                    build + dtb + test ALL targets in TARGETS
#   make CONFIG=aarch64-qemu run    single-target focus
#   make test CONFIG=rv64-qemu      test one target only
CONFIG ?= rv64-qemu
TARGETS ?= rv64-qemu

# focus a single target when CONFIG is given on the command line
ifeq ($(origin CONFIG),command line)
TARGETS := $(CONFIG)
endif

BUILD := $(CURDIR)/build/$(CONFIG)
include configs/$(CONFIG).mk


KERNELARGS := CC='$(CC)' LD='$(LD)' OBJCOPY='$(OBJCOPY)' OBJDUMP='$(OBJDUMP)' \
              READELF='$(READELF)' SIZE='$(SIZE)' NM='$(NM)' STRIP='$(STRIP)' \
              ARCH='$(ARCH)' ARCHFLAGS='$(ARCHFLAGS)' \
              LDARCHFLAGS='$(LDARCHFLAGS)' BUILD='$(BUILD)'

all: $(addprefix all-,$(TARGETS))

all-%:
	$(MAKE) CONFIG=$* build

# guest applications (freestanding userspace ELFs)
apps: $(addprefix apps-,$(TARGETS))

apps-%:
	$(MAKE) CONFIG=$* apps-build

apps-build:
	$(MAKE) -C apps CC='$(CC)' LD='$(LD)' ARCHFLAGS='$(ARCHFLAGS)' \
	  LDARCHFLAGS='$(LDARCHFLAGS)' BUILD='$(BUILD)'

build:
	$(MAKE) -C kernel $(KERNELARGS)

# boot dtb: QEMU's own dtb + moosk overlay (test/dts)
$(BUILD)/moos.dtb:
	$(QEMU) $(QEMU_DTBFLAGS),dumpdtb=$(BUILD)/virt.dtb -display none
	$(DTC) -@ -o $(BUILD)/moos.dtbo test/dts/default-mount.dts
	$(FDTOVERLAY) -i $(BUILD)/virt.dtb -o $(BUILD)/moos.dtb $(BUILD)/moos.dtbo

dtb: $(BUILD)/moos.dtb

dtb-all: $(addprefix dtb-,$(TARGETS))

dtb-%:
	$(MAKE) CONFIG=$* dtb

run: build
	$(QEMU) $(QEMUFLAGS)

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

test: build/testenv
	$(LLVM_BUILD)/bin/llvm-lit -q test/

fmt:
	find kernel \( -name '*.c' -o -name '*.h' \) -print0 | xargs -0 $(LLVM_BINDIR)/clang-format -i

clean:
	$(MAKE) -C kernel BUILD='$(BUILD)' clean

clean-all:
	rm -rf $(CURDIR)/build

.PHONY: all apps build dtb dtb-all run gdb lldb size disasm headers symbols test fmt clean clean-all
