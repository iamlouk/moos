-- base.dhall — shared defaults for all targets. Per-target configs merge
-- over this with `//` (Dhall record combine = inheritance/specialization).
let Schema = ./schema.dhall

let base
    : Schema
    = { toolchain =
        { llvm_prefix = "/opt/homebrew/opt/llvm"
        , llvm_build = "../llvm-project/build/rel+deb"
        , linux = "../linux"
        }
      , build = { opt = "O2", debug = True }
      , arch = "unset"
      , archflags = ""
      , ldarchflags = ""
      , qemu =
        { binary = "qemu"
        , mem = "128M"
        , smp = 1
        , flags = ""
        , vserialflags = None Text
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
      , sched.tick_hz = 100
      , dev =
        { archdts = ""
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
        , virtio = [] : List { base : Text, size : Text, irq : Text }
        , earlycon = Some "sbi"
        , stdout = "/uart@10000000"
        }
      , extra = [] : List { key : Text, value : Text }
      }

in  base
