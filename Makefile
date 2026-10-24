# moos — minimal OS for RV64G
BUILD := $(CURDIR)/build

CONFIG ?= default
include configs/$(CONFIG).mk

KERNELARGS := CC='$(CC)' LD='$(LD)' OBJCOPY='$(OBJCOPY)' OBJDUMP='$(OBJDUMP)' \
              READELF='$(READELF)' SIZE='$(SIZE)' NM='$(NM)' STRIP='$(STRIP)' \
              TARGET='$(TARGET)' ARCH='$(ARCH)' MARCH='$(MARCH)' MABI='$(MABI)' \
              BUILD='$(BUILD)'

all:
	$(MAKE) -C kernel $(KERNELARGS)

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

clean:
	$(MAKE) -C kernel BUILD='$(BUILD)' clean

.PHONY: all run gdb lldb size disasm headers symbols clean
