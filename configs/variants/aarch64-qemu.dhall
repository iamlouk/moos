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

let cfg
    : Schema
    = let base
          : ../schema.dhall
          = ../base.dhall

      in        base
            //  { arch = "arm64"
                , toolchain =
                        base.toolchain
                    //  { rust =
                                base.toolchain.rust
                            //  { target = "aarch64-unknown-none" }
                        }
                , archflags =
                  [ "--target=aarch64-unknown-elf"
                  , "-march=armv8-a+fp"
                  , "-mstrict-align"
                  ]
                , ldarchflags = [ "-m", "aarch64elf" ]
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
                  , kernelArgs = [ "-kernel", "\$(BUILD)/moosk" ]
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
                      ArchDts.AArch64
                        { cpu_address_cells = 1
                        , cpus =
                          [ { reg = [ 0 ]
                            , compatible = "arm,armv8"
                            , isa = None Text
                            , mmu_type = None Text
                            }
                          , { reg = [ 1 ]
                            , compatible = "arm,armv8"
                            , isa = None Text
                            , mmu_type = None Text
                            }
                          , { reg = [ 2 ]
                            , compatible = "arm,armv8"
                            , isa = None Text
                            , mmu_type = None Text
                            }
                          , { reg = [ 3 ]
                            , compatible = "arm,armv8"
                            , isa = None Text
                            , mmu_type = None Text
                            }
                          ]
                        , gic =
                          { base = 0x8000000
                          , size = 0x10000
                          , redist_base = 0x80a0000
                          , redist_size = 0x80000
                          }
                        }
                  , model = "moos,virt"
                  , memory_base = 0x40000000
                  , memory_size = 0x8000000
                  , uart =
                    { compatible = "arm,pl011"
                    , base = 0x9000000
                    , size = 0x1000
                    , irq = [ 0, 0x1, 0x4 ]
                    , clock = 24000000
                    }
                  , virtio =
                    [ { base = 0xa000000, size = 0x200, irq = [ 0, 0x10, 0x4 ] }
                    , { base = 0xa000200, size = 0x200, irq = [ 0, 0x11, 0x4 ] }
                    , { base = 0xa000400, size = 0x200, irq = [ 0, 0x12, 0x4 ] }
                    , { base = 0xa000600, size = 0x200, irq = [ 0, 0x13, 0x4 ] }
                    , { base = 0xa000800, size = 0x200, irq = [ 0, 0x14, 0x4 ] }
                    , { base = 0xa000a00, size = 0x200, irq = [ 0, 0x15, 0x4 ] }
                    , { base = 0xa000c00, size = 0x200, irq = [ 0, 0x16, 0x4 ] }
                    , { base = 0xa000e00, size = 0x200, irq = [ 0, 0x17, 0x4 ] }
                    , { base = 0xa001000, size = 0x200, irq = [ 0, 0x18, 0x4 ] }
                    , { base = 0xa001200, size = 0x200, irq = [ 0, 0x19, 0x4 ] }
                    ]
                  , earlycon = Some "pl011"
                  , stdout = "/uart@9000000"
                  }
                }
          : ../schema.dhall

let llvmPrefix = "/opt/homebrew/opt/llvm"

let llvmBuild = env:HOME as Text ++ "/dev/llvm-project/build/rel+deb"

let toolchains
    : duild.Toolchains
    = { clang = Some
        { cc = llvmPrefix ++ "/bin/clang"
        , cxx = llvmPrefix ++ "/bin/clang"
        , ld = "/opt/homebrew/opt/lld/bin/ld.lld"
        , ar = llvmPrefix ++ "/bin/llvm-ar"
        , flags = [] : List Text
        }
      , GCC =
          None
            { cc : Text, cxx : Text, ld : Text, ar : Text, flags : List Text }
      , Rust = Some
        { cargo = cfg.toolchain.rust.cargo
        , rustc = cfg.toolchain.rust.rustc
        , target = cfg.toolchain.rust.target
        }
      , QEMU = Some { binary = cfg.qemu.binary, flags = [] : List Text }
      , llvm = Some { prefix = llvmPrefix, build = llvmBuild }
      }

in    { id = "aarch64-qemu"
      , config = cfg
      , toolchains
      , build = moosk.mkBuild { id = "aarch64-qemu", cfg, tc = toolchains }
      }
    : moosk.MooskVariant
