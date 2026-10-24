# configs/x86_64-qemu.mk — x86_64 QEMU pc machine (TCG on this Mac).
# Boot: flat multiboot image (a.out-kludge header), QEMU -kernel enters it
# in 32-bit protected mode; the stub raises long mode. No -dtb support on
# x86 machines: the boot dtb rides in fw_cfg (opt/moos-dtb).
include configs/common.mk

ARCH        := x86_64
ARCHFLAGS   := --target=x86_64-unknown-elf -mno-red-zone -mno-sse -mno-sse2 \
               -mno-mmx -msoft-float
LDARCHFLAGS := -m elf_x86_64

QEMU      ?= qemu-system-x86_64
MEM       ?= 128M
# -kernel takes the FLAT image (moosk.bin); the dtb is passed via fw_cfg.
# virtio devices are virtio-*-pci here (no virtio-mmio on x86 machines).
QEMUFLAGS := -machine pc -smp 1 -m $(MEM) -nographic \
             -kernel $(BUILD)/moosk.bin \
             -fw_cfg name=opt/moos-dtb,file=$(BUILD)/moos.dtb
# interactive second shell: virtconsole on a host TCP socket (telnet it)
VSERIALFLAGS := -chardev socket,id=vs0,host=127.0.0.1,port=4547,server=on,wait=off \
                -device virtio-serial-pci,disable-legacy=on \
                -device virtconsole,chardev=vs0
