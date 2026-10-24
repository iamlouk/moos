# configs/aarch64-qemu.mk — AArch64 QEMU virt, hvf on this MacBook
include configs/common.mk

ARCH        := arm64
ARCHFLAGS   := --target=aarch64-unknown-elf -march=armv8-a -mgeneral-regs-only \
               -mstrict-align
LDARCHFLAGS := -m aarch64elf

# machine: native virtualization via Hypervisor.framework (GICv3 only on
# hvf); virtio-mmio-transports=8 keeps devices in the dtb-listed slots
# (arm virt attaches to transports in decreasing address order)
QEMU      ?= qemu-system-aarch64
QEMUFLAGS := -accel hvf -machine virt,gic-version=3,virtio-mmio-transports=8 \
             -cpu host -smp 1 -nographic -kernel $(BUILD)/moosk
