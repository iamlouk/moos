-- rv64-qemu.dhall — RISC-V QEMU virt (TCG)
-- machine (imafdc + B bundle, soft lp64 kernel ABI, S-mode+MMU on the CPU)
-- default bios = OpenSBI fw_dynamic: hart enters moosk at 0x80200000 in S-mode
let base : ./schema.dhall = ./base.dhall
in
( base //
    { arch = "rv64"
    , archflags =
        "--target=riscv64-unknown-elf -march=rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs -mabi=lp64 -mcmodel=medany"
    , ldarchflags = "-m elf64lriscv --no-relax"
    , qemu =
        { binary = "qemu-system-riscv64"
        , mem = "128M"
        , smp = 1
        -- modern virtio-mmio (v2) transports: the drivers negotiate VERSION_1
        , flags =
            "-machine virt -cpu rv64,zba=true,zbb=true,zbc=true,zbs=true -smp 1 -m 128M -nographic -global virtio-mmio.force-legacy=off -kernel $(BUILD)/moosk"
        -- interactive second shell: virtconsole on a host TCP socket (telnet it)
        , vserialflags =
            "-chardev socket,id=vs0,host=127.0.0.1,port=4545,server=on,wait=off -device virtio-serial-device -device virtconsole,chardev=vs0"
        }
    }
) : ./schema.dhall
