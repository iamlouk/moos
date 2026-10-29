-- aarch64-qemu.dhall — AArch64 QEMU virt, hvf on this MacBook
-- native virtualization via Hypervisor.framework (GICv3 only on hvf);
-- virtio-mmio-transports=8 keeps devices in the dtb-listed slots
-- (arm virt attaches to transports in decreasing address order)
let base : ./schema.dhall = ./base.dhall
in
( base //
    { arch = "arm64"
    , archflags =
        "--target=aarch64-unknown-elf -march=armv8-a -mgeneral-regs-only -mstrict-align"
    , ldarchflags = "-m aarch64elf"
    , qemu =
        { binary = "qemu-system-aarch64"
        , mem = "128M"
        , smp = 1
        , flags =
            "-accel hvf -machine virt,gic-version=3,virtio-mmio-transports=8 -cpu host -smp 1 -m 128M -nographic -global virtio-mmio.force-legacy=off -kernel $(BUILD)/moosk"
        , vserialflags =
            "-chardev socket,id=vs0,host=127.0.0.1,port=4546,server=on,wait=off -device virtio-serial-device -device virtconsole,chardev=vs0"
        }
    }
) : ./schema.dhall
