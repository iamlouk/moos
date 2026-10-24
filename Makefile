# moos — minimal OS for RV64G
BUILD := $(CURDIR)/build

CONFIG ?= default
include configs/$(CONFIG).mk

KERNELARGS := CC='$(CC)' LD='$(LD)' TARGET='$(TARGET)' ARCH='$(ARCH)' \
              MARCH='$(MARCH)' MABI='$(MABI)' BUILD='$(BUILD)'

all:
	$(MAKE) -C kernel $(KERNELARGS)

run: all
	$(QEMU) $(QEMUFLAGS)

gdb: all
	$(QEMU) $(QEMUFLAGS) -s -S

clean:
	$(MAKE) -C kernel BUILD='$(BUILD)' clean

.PHONY: all run gdb clean
