-- aarch64-qemu.dhall — AArch64 QEMU virt variant: the schema config (arch,
-- archflags, drivers, device tree, QEMU invocation) + toolchains + the duild
-- build graph. Variant id = build dir name (build/aarch64-qemu/).
--
-- machine: hvf on this MacBook (native virtualization via
-- Hypervisor.framework, GICv3 only on hvf); virtio-mmio-transports=10 keeps
-- devices in the dtb-listed slots (arm virt attaches to transports in
-- decreasing address order).
let duild = ../../utils/duild/duild.dhall
let moosk = ../../duild.dhall
let Schema = ../schema.dhall
let ArchDts = (../dts-types.dhall).ArchDts
let cfg : Schema =
      let base : ../schema.dhall = ../base.dhall
      in (base //
            { arch = "arm64"
            , toolchain =
              base.toolchain //
                { rust = base.toolchain.rust // { target = "aarch64-unknown-none" }
                }
            , archflags =
              [ "--target=aarch64-unknown-elf"
              , "-march=armv8-a+fp"
              , "-mstrict-align"
              -- reserve x18 like rv64 reserves tp (-ffixed-x4): on an
              -- arm64 macOS host the host kernel zeroes x18 on
              -- preemption/signal resume, so no moosk code may keep
              -- live state in it (mirrors the rv64 pattern)
              , "-ffixed-x18"
              ]
            -- --emit-relocs keeps the static relocs in the ELF (non-alloc
            -- sections, invisible to QEMU/hardware loads) so the host
            -- runner can load this SAME binary at a host-mappable base
            -- (macOS arm64 only allows MAP_FIXED at >= 1 TiB) and apply
            -- the load delta itself; QEMU loads the PT_LOADs unchanged.
            , ldarchflags = ["-m", "aarch64elf", "--emit-relocs"]
            , qemu =
              { binary = "qemu-system-aarch64"
              , mem = "128M"
              , smp = 4
              , flags =
                [ "-accel"
                , "hvf"
                , "-machine"
                , "virt,gic-version=3,virtio-mmio-transports=10"
                , "-cpu"
                , "host"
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
              , vserialflags =
                [ "-chardev"
                , "socket,id=vs0,host=127.0.0.1,port=4546,server=on,wait=off"
                , "-device"
                , "virtio-serial-device"
                , "-device"
                , "virtconsole,chardev=vs0"
                ]
              }
            , drivers =
              { uart_ns16550a = False
              , uart_ns16550a_pio = False
              , uart_pl011 = True
              , uart_host_console = True
              , hostfs = True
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
                  ArchDts.AArch64
                    { cpu_address_cells = 1
                    , cpus =
                      [ { reg = [0]
                        , compatible = "arm,armv8"
                        , isa = None Text
                        , mmu_type = None Text
                        }
                      , { reg = [1]
                        , compatible = "arm,armv8"
                        , isa = None Text
                        , mmu_type = None Text
                        }
                      , { reg = [2]
                        , compatible = "arm,armv8"
                        , isa = None Text
                        , mmu_type = None Text
                        }
                      , { reg = [3]
                        , compatible = "arm,armv8"
                        , isa = None Text
                        , mmu_type = None Text
                        }
                      ]
                    , gic =
                      { base = 134217728
                      , size = 65536
                      , redist_base = 134873088
                      , redist_size = 524288
                      }
                    }
                , model = "moos,virt"
                , memory_base = 1073741824
                , memory_size = 134217728
                , uart =
                  { compatible = "arm,pl011"
                  , base = 150994944
                  , size = 4096
                  , irq = [0, 1, 4]
                  , clock = 24000000
                  }
                , virtio =
                  [ { base = 167772160, size = 512, irq = [0, 16, 4] }
                  , { base = 167772672, size = 512, irq = [0, 17, 4] }
                  , { base = 167773184, size = 512, irq = [0, 18, 4] }
                  , { base = 167773696, size = 512, irq = [0, 19, 4] }
                  , { base = 167774208, size = 512, irq = [0, 20, 4] }
                  , { base = 167774720, size = 512, irq = [0, 21, 4] }
                  , { base = 167775232, size = 512, irq = [0, 22, 4] }
                  , { base = 167775744, size = 512, irq = [0, 23, 4] }
                  , { base = 167776256, size = 512, irq = [0, 24, 4] }
                  , { base = 167776768, size = 512, irq = [0, 25, 4] }
                  ]
                , earlycon = Some "pl011"
                , stdout = "/uart@9000000"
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
in ({ id = "aarch64-qemu"
    , config = cfg
    , toolchains = toolchains
    , build =
      moosk.mkBuild
        { id = "aarch64-qemu"
        , cfg = cfg
        , tc = toolchains
        , variant = "configs/variants/aarch64-qemu.dhall"
        }
    } : moosk.MooskVariant)
