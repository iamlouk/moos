-- rv64-qemu.dhall — RISC-V QEMU virt (TCG)
-- machine (imafdc + B bundle, soft lp64 kernel ABI, S-mode+MMU on the CPU)
-- default bios = OpenSBI fw_dynamic: hart enters moosk at 0x80200000 in S-mode
let base
    : ../schema.dhall
    = ../base.dhall

in        base
      //  { arch = "rv64"
          , archflags =
              "--target=riscv64-unknown-elf -march=rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs -mabi=lp64 -mcmodel=medany -ffixed-x4"
              -- -ffixed-x4: x4/tp holds &cpus[cpu] (per-cpu, asm-visible);
              -- without it the compiler treats tp as a normal register
              -- and this_cpu() reads garbage (the SMP wedges)
          , ldarchflags = "-m elf64lriscv --no-relax"
          , qemu =
            { binary = "qemu-system-riscv64"
            , mem = "128M"
            , smp = 4
            , -- modern virtio-mmio (v2) transports: the drivers negotiate VERSION_1
              flags =
                "-machine virt -cpu rv64,zba=true,zbb=true,zbc=true,zbs=true -smp 4 -m 128M -nographic -global virtio-mmio.force-legacy=off -device virtio-rng-device -kernel \$(BUILD)/moosk"
            , -- interactive second shell: virtconsole on a host TCP socket (telnet it)
              vserialflags = Some
                "-chardev socket,id=vs0,host=127.0.0.1,port=4545,server=on,wait=off -device virtio-serial-device -device virtconsole,chardev=vs0"
            }
          , drivers =
            { uart_ns16550a = True
            , uart_ns16550a_pio = False
            , uart_pl011 = False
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
                    interrupt-parent = <&plic>;

                    cpus {
                        #address-cells = <1>;
                        #size-cells = <0>;
                        timebase-frequency = <10000000>;

                        cpu@0 {
                            device_type = "cpu";
                            compatible = "riscv";
                            reg = <0>;
                            status = "okay";
                            riscv,isa = "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs";
                            mmu-type = "riscv,sv48";

                            cpu_intc0: interrupt-controller {
                                #interrupt-cells = <1>;
                                interrupt-controller;
                                compatible = "riscv,cpu-intc";
                            };
                        };

                        cpu@1 {
                            device_type = "cpu";
                            compatible = "riscv";
                            reg = <1>;
                            status = "okay";
                            riscv,isa = "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs";
                            mmu-type = "riscv,sv48";

                            cpu_intc1: interrupt-controller {
                                #interrupt-cells = <1>;
                                interrupt-controller;
                                compatible = "riscv,cpu-intc";
                            };
                        };

                        cpu@2 {
                            device_type = "cpu";
                            compatible = "riscv";
                            reg = <2>;
                            status = "okay";
                            riscv,isa = "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs";
                            mmu-type = "riscv,sv48";

                            cpu_intc2: interrupt-controller {
                                #interrupt-cells = <1>;
                                interrupt-controller;
                                compatible = "riscv,cpu-intc";
                            };
                        };

                        cpu@3 {
                            device_type = "cpu";
                            compatible = "riscv";
                            reg = <3>;
                            status = "okay";
                            riscv,isa = "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs";
                            mmu-type = "riscv,sv48";

                            cpu_intc3: interrupt-controller {
                                #interrupt-cells = <1>;
                                interrupt-controller;
                                compatible = "riscv,cpu-intc";
                            };
                        };
                    };

                    clint: clint@2000000 {
                        compatible = "sifive,clint0", "riscv,clint0";
                        reg = <0x0 0x2000000 0x0 0x10000>;
                        interrupts-extended = <&cpu_intc0 3 &cpu_intc0 7
                                               &cpu_intc1 3 &cpu_intc1 7
                                               &cpu_intc2 3 &cpu_intc2 7
                                               &cpu_intc3 3 &cpu_intc3 7>;
                    };

                    plic: plic@c000000 {
                        compatible = "riscv,plic0", "sifive,plic-1.0.0";
                        reg = <0x0 0xc000000 0x0 0x600000>;
                        riscv,ndev = <95>;
                        interrupt-controller;
                        #interrupt-cells = <1>;
                        interrupts-extended = <&cpu_intc0 11 &cpu_intc0 9
                                               &cpu_intc1 11 &cpu_intc1 9
                                               &cpu_intc2 11 &cpu_intc2 9
                                               &cpu_intc3 11 &cpu_intc3 9>;
                    };
                ''
            , model = "moos,virt"
            , memory_base = "80000000"
            , memory_size = "8000000"
            , uart =
              { compatible = "ns16550a"
              , base = "10000000"
              , size = "100"
              , irq = "10"
              , clock = 3686400
              }
            , virtio =
              [ { base = "10001000", size = "1000", irq = "1" }
              , { base = "10002000", size = "1000", irq = "2" }
              , { base = "10003000", size = "1000", irq = "3" }
              , { base = "10004000", size = "1000", irq = "4" }
              , { base = "10005000", size = "1000", irq = "5" }
              , { base = "10006000", size = "1000", irq = "6" }
              , { base = "10007000", size = "1000", irq = "7" }
              , { base = "10008000", size = "1000", irq = "8" }
              ]
            , earlycon = Some "sbi"
            , stdout = "/uart@10000000"
            }
          }
    : ../schema.dhall
