-- x86_64-qemu.dhall — x86_64 QEMU pc machine (TCG on this Mac).
-- Boot: flat multiboot image (a.out-kludge header), QEMU -kernel enters it
-- in 32-bit protected mode; the stub raises long mode. No -dtb support on
-- x86 machines: the boot dtb rides in fw_cfg (opt/moos-dtb).
-- virtio devices are virtio-*-pci here (no virtio-mmio on x86 machines).
let base
    : ../schema.dhall
    = ../base.dhall

in        base
      //  { arch = "x86_64"
          , toolchain =
              base.toolchain
            //  { rust = base.toolchain.rust // { target = "x86_64-unknown-none" } }
          , archflags =
              "--target=x86_64-unknown-elf -mno-red-zone -mno-sse -mno-sse2 -mno-mmx -msoft-float"
              -- soft-float C: the kernel stack is not 16-byte aligned on
              -- every path, so SSE spills would fault; the Rust wasm staticlib
              -- uses SSE2 on its own (trap path fxsave/fxrstors XMM state)
          , ldarchflags = "-m elf_x86_64"
          , qemu =
            { binary = "qemu-system-x86_64"
            , mem = "128M"
            , smp = 1
            , -- -kernel takes the FLAT image (moosk.bin); the dtb is passed via fw_cfg.
              flags =
                "-machine pc -smp 1 -m 128M -nographic -device virtio-rng-pci,disable-legacy=on -kernel \$(BUILD)/moosk.bin -fw_cfg name=opt/moos-dtb,file=\$(BUILD)/moos.dtb"
            , vserialflags = Some
                "-chardev socket,id=vs0,host=127.0.0.1,port=4547,server=on,wait=off -device virtio-serial-pci,disable-legacy=on -device virtconsole,chardev=vs0"
            }
          , drivers =
            { uart_ns16550a = False
            , uart_ns16550a_pio = True
            , uart_pl011 = False
            , virtio = True
            , virtio_mmio = False
            , virtio_pci = True
            , vserial = True
            , rng = True
            , p9 = True
            , block = True
            , virtio_blk = True
            , rust_fs = True
            , gpu = False
            , kbd = False
            }
          , kernel.shell2 = True

          , dev =
            { archdts =
              < X86_64 =
                { cpu_address_cells = 2
                , cpus =
                  [ { reg = [ 0, 0 ], compatible = "x86", isa = None Text, mmu_type = None Text } ]
                }
              >
            , model = "moos,pc"
            , memory_base = 0x0
            , memory_size = 0x8000000
            , uart =
              { compatible = "ns16550a-pio"
              , base = 0x3f8
              , size = 0x8
              , irq = [ 4 ]
              , clock = 1843200
              }
            , virtio = [] : List { base : Natural, size : Natural, irq : List Natural }
            , earlycon = None Text
            , stdout = "/uart@3f8"
            }
          }
    : ../schema.dhall
