# moos — minimal OS for RV64G
BUILD := $(CURDIR)/build

CONFIG ?= default
include configs/$(CONFIG).mk

KERNELARGS := CC='$(CC)' LD='$(LD)' OBJCOPY='$(OBJCOPY)' OBJDUMP='$(OBJDUMP)' \
              READELF='$(READELF)' SIZE='$(SIZE)' NM='$(NM)' STRIP='$(STRIP)' \
              TARGET='$(TARGET)' ARCH='$(ARCH)' MARCH='$(MARCH)' MABI='$(MABI)' \
              BUILD='$(BUILD)'

LLVM_BUILD ?= ../llvm-project/build/rel+deb
LINUX      ?= ../linux
DTC        ?= $(LINUX)/scripts/dtc/dtc
FDTOVERLAY ?= $(LINUX)/scripts/dtc/fdtoverlay

all:
	$(MAKE) -C kernel $(KERNELARGS)

# boot dtb: QEMU virt's own dtb + moosk overlay (test/dts)
$(BUILD)/moos.dtb:
	$(QEMU) -machine virt,dumpdtb=$(BUILD)/virt.dtb -display none
	$(DTC) -@ -o $(BUILD)/moos.dtbo test/dts/default-mount.dts
	$(FDTOVERLAY) -i $(BUILD)/virt.dtb -o $(BUILD)/moos.dtb $(BUILD)/moos.dtbo

dtb: $(BUILD)/moos.dtb

run: all
	$(QEMU) $(QEMUFLAGS)

# terminal 1: make gdb   — QEMU suspended, gdbstub on localhost:1234
# terminal 2: make lldb
gdb: all
	$(QEMU) $(QEMUFLAGS) -s -S

lldb:
	$(LLDB) $(BUILD)/moosk -o 'gdb-remote localhost:1234'

size disasm headers symbols:
	$(MAKE) -C kernel $(KERNELARGS) $@

test: all dtb
	$(LLVM_BUILD)/bin/llvm-lit test/

fmt:
	find kernel \( -name '*.c' -o -name '*.h' \) -print0 | xargs -0 $(LLVM_BINDIR)/clang-format -i

clean:
	$(MAKE) -C kernel BUILD='$(BUILD)' clean

.PHONY: all dtb run gdb lldb size disasm headers symbols test fmt clean
