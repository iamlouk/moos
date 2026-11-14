-- x86_64-qemu.dhall — x86_64 QEMU pc machine variant (TCG on this Mac): the
-- schema config (arch, archflags, drivers, device tree, QEMU invocation) +
-- toolchains + the duild build graph. Variant id = build dir name
-- (build/x86_64-qemu/).
--
-- boot: flat multiboot image (a.out-kludge header), QEMU -kernel enters it in
-- 32-bit protected mode; the stub raises long mode. No -dtb support on x86
-- machines: the boot dtb rides in fw_cfg (opt/moos-dtb). virtio devices are
-- virtio-*-pci here (no virtio-mmio on x86 machines).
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
            //  { arch = "x86_64"
                , toolchain =
                        base.toolchain
                    //  { rust =
                                base.toolchain.rust
                            //  { target = "x86_64-unknown-none" }
                        }
                , archflags =
                  [ "--target=x86_64-unknown-elf"
                  , "-mno-red-zone"
                  , "-mno-sse"
                  , "-mno-sse2"
                  , "-mno-mmx"
                  , "-msoft-float"
                  ]
                , ldarchflags = [ "-m", "elf_x86_64" ]
                , qemu =
                  { binary = "qemu-system-x86_64"
                  , mem = "128M"
                  , smp = 1
                  , flags =
                    [ "-machine"
                    , "pc"
                    , "-nographic"
                    , "-device"
                    , "virtio-rng-pci,disable-legacy=on"
                    ]
                  , -- -kernel takes the FLAT image (moosk.bin); the dtb is passed via fw_cfg.
                    kernelArgs =
                    [ "-kernel"
                    , "\$(BUILD)/moosk.bin"
                    , "-fw_cfg"
                    , "name=opt/moos-dtb,file=\$(BUILD)/moos.dtb"
                    ]
                  , vserialflags =
                    [ "-chardev"
                    , "socket,id=vs0,host=127.0.0.1,port=4547,server=on,wait=off"
                    , "-device"
                    , "virtio-serial-pci,disable-legacy=on"
                    , "-device"
                    , "virtconsole,chardev=vs0"
                    ]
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
                      ArchDts.X86_64
                        { cpu_address_cells = 2
                        , cpus =
                          [ { reg = [ 0, 0 ]
                            , compatible = "x86"
                            , isa = None Text
                            , mmu_type = None Text
                            }
                          ]
                        }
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
                  , virtio =
                      [] : List
                             { base : Natural
                             , size : Natural
                             , irq : List Natural
                             }
                  , earlycon = None Text
                  , stdout = "/uart@3f8"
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

in    { id = "x86_64-qemu"
      , config = cfg
      , toolchains
      , build = moosk.mkBuild { id = "x86_64-qemu", cfg, tc = toolchains }
      }
    : moosk.MooskVariant
