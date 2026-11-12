-- rv64-qemu.dhall — RISC-V QEMU virt (TCG)
-- machine (imafdc + B bundle, hard-float lp64d kernel ABI, S-mode+MMU on
-- the CPU; trap/switch paths save f0-f31+fcsr, see arch/rv64/switch.S)
-- default bios = OpenSBI fw_dynamic: hart enters moosk at 0x80200000 in S-mode
let base
    : ../schema.dhall
    = ../base.dhall

in        base
      //  { arch = "rv64"
          , toolchain =
              base.toolchain
            //  { rust = base.toolchain.rust // { target = "riscv64gc-unknown-none-elf" } }
          , archflags =
              "--target=riscv64-unknown-elf -march=rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs -mabi=lp64d -mcmodel=medany -ffixed-x4"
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
                "-machine virt -cpu rv64,zba=true,zbb=true,zbc=true,zbs=true -smp 4 -m 128M -nographic -global virtio-mmio.force-legacy=off -device virtio-rng-device -device virtio-gpu-device,xres=640,yres=480 -device virtio-keyboard-device -kernel \$(BUILD)/moosk"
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
            , block = True
            , virtio_blk = True
            , rust_fs = True
            , gpu = True
            , kbd = True
            }
          , kernel.shell2 = True
          , dev =
            { archdts =
              < Riscv =
                { cpu_address_cells = 1
                , timebase = 10000000
                , cpus =
                  [ { reg = [ 0 ], compatible = "riscv", isa = Some "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs", mmu_type = Some "riscv,sv48" }
                  , { reg = [ 1 ], compatible = "riscv", isa = Some "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs", mmu_type = Some "riscv,sv48" }
                  , { reg = [ 2 ], compatible = "riscv", isa = Some "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs", mmu_type = Some "riscv,sv48" }
                  , { reg = [ 3 ], compatible = "riscv", isa = Some "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs", mmu_type = Some "riscv,sv48" }
                  ]
                , clint = { base = 0x2000000, size = 0x10000 }
                , plic = { base = 0xc000000, size = 0x600000, ndev = 95 }
                }
              >
            , model = "moos,virt"
            , memory_base = 0x80000000
            , memory_size = 0x8000000
            , uart =
              { compatible = "ns16550a"
              , base = 0x10000000
              , size = 0x100
              , irq = [ 10 ]
              , clock = 3686400
              }
            , virtio =
              [ { base = 0x10001000, size = 0x1000, irq = [ 1 ] }
              , { base = 0x10002000, size = 0x1000, irq = [ 2 ] }
              , { base = 0x10003000, size = 0x1000, irq = [ 3 ] }
              , { base = 0x10004000, size = 0x1000, irq = [ 4 ] }
              , { base = 0x10005000, size = 0x1000, irq = [ 5 ] }
              , { base = 0x10006000, size = 0x1000, irq = [ 6 ] }
              , { base = 0x10007000, size = 0x1000, irq = [ 7 ] }
              , { base = 0x10008000, size = 0x1000, irq = [ 8 ] }
                          ]
            , earlycon = Some "sbi"
            , stdout = "/uart@10000000"
            }
          }
    : ../schema.dhall
