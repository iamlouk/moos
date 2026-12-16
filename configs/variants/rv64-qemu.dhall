-- rv64-qemu.dhall — RISC-V QEMU virt (TCG) variant: the schema config
-- (arch, archflags, drivers, device tree, QEMU invocation) + toolchains + the
-- duild build graph. Variant id = build dir name (build/rv64-qemu/).
--
-- machine: imafdc + B bundle, hard-float lp64d kernel ABI, S-mode+MMU on the
-- CPU (trap/switch paths save f0-f31+fcsr, see arch/rv64/switch.S); default
-- bios = OpenSBI fw_dynamic, hart enters moosk at 0x80200000 in S-mode.
let duild = ../../utils/duild/duild.dhall
let moosk = ../../duild.dhall
let Schema = ../schema.dhall
let ArchDts = (../dts-types.dhall).ArchDts
let cfg : Schema =
      let base : ../schema.dhall = ../base.dhall
      in (base //
            { arch = "rv64"
            , toolchain =
              base.toolchain //
                { rust =
                  base.toolchain.rust // { target = "riscv64gc-unknown-none-elf" }
                }
            , archflags =
              [ "--target=riscv64-unknown-elf"
              , "-march=rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs"
              , "-mabi=lp64d"
              , "-mcmodel=medany"
              , "-ffixed-x4"
              ]
            , ldarchflags = ["-m", "elf64lriscv", "--no-relax"]
            , qemu =
              { binary = "qemu-system-riscv64"
              , mem = "128M"
              , smp = 4
              -- modern virtio-mmio (v2) transports: the drivers negotiate VERSION_1
              , flags =
                [ "-machine"
                , "virt"
                , "-cpu"
                , "rv64,zba=true,zbb=true,zbc=true,zbs=true"
                , "-nographic"
                , "-global"
                , "virtio-mmio.force-legacy=off"
                , "-device"
                , "virtio-rng-device"
                , "-device"
                , "virtio-gpu-device,xres=640,yres=480"
                , "-device"
                , "virtio-keyboard-device"
                ]
              , kernelArgs = ["-kernel", "\$(BUILD)/moosk"]
              -- interactive second shell: virtconsole on a host TCP socket (telnet it)
              , vserialflags =
                [ "-chardev"
                , "socket,id=vs0,host=127.0.0.1,port=4545,server=on,wait=off"
                , "-device"
                , "virtio-serial-device"
                , "-device"
                , "virtconsole,chardev=vs0"
                ]
              }
            , drivers =
              { uart_ns16550a = True
              , uart_ns16550a_pio = False
              , uart_pl011 = False
              , uart_host_console = False
              , hostfs = False
              , virtio = True
              , virtio_mmio = True
              , virtio_pci = False
              , vserial = True
              , vrng = True
              , p9 = True
              , block = True
              , virtio_blk = True
              , rust_fs = True
              , gpu = True
              , kbd = True
              , net = True
              }
            , kernel = { shell2 = True }
            , dev =
              base.dev //
                { archdts =
                  ArchDts.Riscv
                    { cpu_address_cells = 1
                    , timebase = 10000000
                    , cpus =
                      [ { reg = [0]
                        , compatible = "riscv"
                        , isa = Some "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs"
                        , mmu_type = Some "riscv,sv48"
                        }
                      , { reg = [1]
                        , compatible = "riscv"
                        , isa = Some "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs"
                        , mmu_type = Some "riscv,sv48"
                        }
                      , { reg = [2]
                        , compatible = "riscv"
                        , isa = Some "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs"
                        , mmu_type = Some "riscv,sv48"
                        }
                      , { reg = [3]
                        , compatible = "riscv"
                        , isa = Some "rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs"
                        , mmu_type = Some "riscv,sv48"
                        }
                      ]
                    , clint = { base = 33554432, size = 65536 }
                    , plic = { base = 201326592, size = 6291456, ndev = 95 }
                    }
                , model = "moos,virt"
                , memory_base = 2147483648
                , memory_size = 134217728
                , uart =
                  { compatible = "ns16550a"
                  , base = 268435456
                  , size = 256
                  , irq = [10]
                  , clock = 3686400
                  }
                , virtio =
                  [ { base = 268439552, size = 4096, irq = [1] }
                  , { base = 268443648, size = 4096, irq = [2] }
                  , { base = 268447744, size = 4096, irq = [3] }
                  , { base = 268451840, size = 4096, irq = [4] }
                  , { base = 268455936, size = 4096, irq = [5] }
                  , { base = 268460032, size = 4096, irq = [6] }
                  , { base = 268464128, size = 4096, irq = [7] }
                  , { base = 268468224, size = 4096, irq = [8] }
                  ]
                , earlycon = Some "sbi"
                , stdout = "/uart@10000000"
                }
            } : ../schema.dhall)
let llvmPrefix = "/opt/homebrew/opt/llvm"
let llvmBuild = env:HOME as Text ++ "/dev/llvm-project/build/rel+deb"
let toolchains : duild.Toolchains =
      { clang =
        Some
          { cc = llvmPrefix ++ "/bin/clang"
          , cxx = llvmPrefix ++ "/bin/clang"
          , ld = "/opt/homebrew/opt/lld/bin/ld.lld"
          , ar = llvmPrefix ++ "/bin/llvm-ar"
          , flags = [] : List Text
          }
      , GCC = None duild.Clang
      , Rust =
        Some
          { cargo = cfg.toolchain.rust.cargo
          , rustc = cfg.toolchain.rust.rustc
          , target = cfg.toolchain.rust.target
          }
      , QEMU = Some { binary = cfg.qemu.binary, flags = [] : List Text }
      , llvm = Some { prefix = llvmPrefix, build = llvmBuild }
      , dtc = None Text
      }
in ({ id = "rv64-qemu"
    , config = cfg
    , toolchains = toolchains
    , build =
      moosk.mkBuild
        { id = "rv64-qemu"
        , cfg = cfg
        , tc = toolchains
        , variant = "configs/variants/rv64-qemu.dhall"
        }
    } : moosk.MooskVariant)
