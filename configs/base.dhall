-- base.dhall — shared defaults for all targets. Per-target configs merge
-- over this with `//` (Dhall record combine = inheritance/specialization).
let Schema = ./schema.dhall

let ArchDts = (./dts-types.dhall).ArchDts

let base
    : Schema
    = { toolchain =
        { linux = "../linux"
        , clang_format = "/opt/homebrew/opt/llvm/bin/clang-format"
        , host_cxx = "/opt/homebrew/opt/llvm/bin/clang++"
        , rust = { cargo = "cargo", rustc = "rustc", target = "" }
        }
      , build = { opt = "O2", debug = True }
      , arch = "unset"
      , archflags = [] : List Text
      , ldarchflags = [] : List Text
      , qemu =
        { binary = "qemu"
        , mem = "128M"
        , smp = 1
        , flags = [] : List Text
        , kernelArgs = [] : List Text
        , vserialflags = [] : List Text
        }
      , drivers =
        { uart_ns16550a = True
        , uart_ns16550a_pio = False
        , uart_pl011 = False
        , virtio = True
        , virtio_mmio = True
        , virtio_pci = False
        , vserial = True
        , vrng = True
        , p9 = True
        , block = True
        , virtio_blk = True
        , rust_fs = True
        , gpu = False
        , kbd = False
        }
      , sched.tick_hz = 100
      , kernel.shell2 = False
      , dev =
        { archdts =
            ArchDts.X86_64
              { cpu_address_cells = 2
              , cpus = [] : List (./dts-types.dhall).Cpu
              }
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
            [] : List { base : Natural, size : Natural, irq : List Natural }
        , earlycon = Some "sbi"
        , stdout = "/uart@10000000"
        }
      , extra = [] : List { key : Text, value : Text }
      }

in  base
