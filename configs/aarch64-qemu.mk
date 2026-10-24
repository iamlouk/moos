# configs/aarch64-qemu.mk — AArch64 QEMU virt, hvf on this MacBook
include configs/common.mk

ARCH        := arm64
ARCHFLAGS   := --target=aarch64-unknown-elf -march=armv8-a -mgeneral-regs-only \
               -mstrict-align -DMOOSK_SHARED_ASPACE=1
LDARCHFLAGS := -m aarch64elf

# machine: native virtualization via Hypervisor.framework (GICv3 only on
# hvf); virtio-mmio-transports=8 keeps devices in the dtb-listed slots
# (arm virt attaches to transports in decreasing address order)
QEMU      ?= qemu-system-aarch64
MEM        ?= 128M
QEMUFLAGS := -accel hvf -machine virt,gic-version=3,virtio-mmio-transports=8 \
             -cpu host -smp 1 -m $(MEM) -nographic \
             -global virtio-mmio.force-legacy=off -kernel $(BUILD)/moosk
# interactive second shell: virtconsole on a host TCP socket (telnet it)
VSERIALFLAGS := -chardev socket,id=vs0,host=127.0.0.1,port=4546,server=on,wait=off \
             -device virtio-serial-device -device virtconsole,chardev=vs0
