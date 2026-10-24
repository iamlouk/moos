# configs/aarch64-qemu.mk — AArch64 QEMU virt, hvf on this MacBook
include configs/common.mk

ARCH        := arm64
ARCHFLAGS   := --target=aarch64-unknown-elf -march=armv8-a
LDARCHFLAGS := -m aarch64elf

# machine: native virtualization via Hypervisor.framework; GICv2 for now
QEMU         ?= qemu-system-aarch64
QEMUFLAGS    := -accel hvf -machine virt,gic-version=2 -cpu host \
                -smp 1 -nographic -kernel $(BUILD)/moosk
QEMU_DTBFLAGS := -machine virt,gic-version=2
