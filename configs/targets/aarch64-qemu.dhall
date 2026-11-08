-- aarch64-qemu.dhall — AArch64 QEMU virt, hvf on this MacBook
-- native virtualization via Hypervisor.framework (GICv3 only on hvf);
-- virtio-mmio-transports=8 keeps devices in the dtb-listed slots
-- (arm virt attaches to transports in decreasing address order)
let base
    : ../schema.dhall
    = ../base.dhall

in        base
      //  { arch = "arm64"
          , archflags =
              "--target=aarch64-unknown-elf -march=armv8-a+fp -mstrict-align"
          , ldarchflags = "-m aarch64elf"
          , qemu =
            { binary = "qemu-system-aarch64"
            , mem = "128M"
            , smp = 4
            , flags =
                "-accel hvf -machine virt,gic-version=3,virtio-mmio-transports=8 -cpu host -smp 4 -m 128M -nographic -global virtio-mmio.force-legacy=off -device virtio-rng-device -kernel \$(BUILD)/moosk"
            , vserialflags = Some
                "-chardev socket,id=vs0,host=127.0.0.1,port=4546,server=on,wait=off -device virtio-serial-device -device virtconsole,chardev=vs0"
            }
          , drivers =
            { uart_ns16550a = False
            , uart_ns16550a_pio = False
            , uart_pl011 = True
            , virtio = True
            , virtio_mmio = True
            , virtio_pci = False
            , vserial = True
            , rng = True
            , p9 = True
            }
          , dev =
            { archdts =
                ''
                    cpus {
                        #address-cells = <1>;
                        #size-cells = <0>;

                        cpu@0 {
                            device_type = "cpu";
                            compatible = "arm,armv8";
                            reg = <0>;
                            status = "okay";
                        };

                        cpu@1 {
                            device_type = "cpu";
                            compatible = "arm,armv8";
                            reg = <1>;
                            status = "okay";
                        };

                        cpu@2 {
                            device_type = "cpu";
                            compatible = "arm,armv8";
                            reg = <2>;
                            status = "okay";
                        };

                        cpu@3 {
                            device_type = "cpu";
                            compatible = "arm,armv8";
                            reg = <3>;
                            status = "okay";
                        };
                    };

                    gic: interrupt-controller@8000000 {
                        compatible = "arm,gic-v3";
                        #interrupt-cells = <3>;
                        interrupt-controller;
                        reg = <0x0 0x8000000 0x0 0x10000>,
                              <0x0 0x80a0000 0x0 0x80000>;
                    };
                ''
            , model = "moos,virt"
            , memory_base = "40000000"
            , memory_size = "8000000"
            , uart =
              { compatible = "arm,pl011"
              , base = "9000000"
              , size = "1000"
              , irq = "0 0x1 0x4"
              , clock = 24000000
              }
            , virtio =
              [ { base = "a000000", size = "200", irq = "0 0x10 0x4" }
              , { base = "a000200", size = "200", irq = "0 0x11 0x4" }
              , { base = "a000400", size = "200", irq = "0 0x12 0x4" }
              , { base = "a000600", size = "200", irq = "0 0x13 0x4" }
              , { base = "a000800", size = "200", irq = "0 0x14 0x4" }
              , { base = "a000a00", size = "200", irq = "0 0x15 0x4" }
              , { base = "a000c00", size = "200", irq = "0 0x16 0x4" }
              , { base = "a000e00", size = "200", irq = "0 0x17 0x4" }
              ]
            , earlycon = Some "pl011"
            , stdout = "/uart@9000000"
            }
          }
    : ../schema.dhall
